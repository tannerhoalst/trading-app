import { decimal, format } from "./fixed.js";
import path from "node:path";
import { Audit, immutableReport } from "./audit.js";
import { validateConfig } from "./config.js";
import { model, MODEL_NAMES } from "./models.js";
import { codeHash, runReplay, verifyReplay } from "./runtime.js";
import { verifyTape } from "./tape.js";
export async function compareModels({
	tape,
	output,
	config,
	expectedEngine = codeHash(),
	trainedArtifact = null,
	trainedArtifacts = trainedArtifact ? { trained_ridge: trainedArtifact } : {},
}) {
	const source = await verifyTape(tape),
		reports = [];
	const profile = Object.values(trainedArtifacts)[0]?.profile ?? "legacy";
	const candidates = MODEL_NAMES.filter(
		(name) =>
			profile !== "ohlc" || !["ensemble", "mean_reversion"].includes(name),
	).map((name) => ({ name, artifact: model(name, { profile }).artifact }));
	for (const [name, artifact] of Object.entries(trainedArtifacts)) {
		const expected = {
			trained_ridge: "price_only",
			gbdt_constant: "gbdt_constant",
			gbdt_linear: "gbdt_linear",
		};
		if (
			!Object.hasOwn(expected, name) ||
			artifact.name !== expected[name] ||
			artifact.profile !== profile
		)
			throw new Error("Invalid comparison candidate");
		candidates.push({ name, artifact });
	}
	const registry = new Audit(path.join(output, "registry"), {
		schema_version: 1,
		source,
		config,
		candidates,
		scenarios: ["base", "pessimistic"],
	});
	try {
		for (const stress of [false, true])
			for (const candidate of candidates) {
				const scenario = stress ? "pessimistic" : "base",
					id = `${scenario}-${candidate.name}`;
				registry.append({ state: "started", id });
				try {
					const c = stress
						? validateConfig({
								...config,
								taker_fee_bps: config.taker_fee_bps * 2,
								impact_bps: config.impact_bps * 2,
								transport_latency_ms: config.transport_latency_ms * 2,
								participation_bps: Math.max(
									1,
									Math.floor(config.participation_bps / 2),
								),
							})
						: config;
					const directory = path.join(output, id);
					const report = await runReplay({
						tape,
						output: directory,
						config: c,
						modelName: candidate.name,
						artifact: candidate.artifact,
					});
					if (report.engine_sha256 !== expectedEngine)
						throw new Error("Comparison engine changed during evaluation");
					const parity = verifyReplay(directory);
					const result = {
						scenario,
						model: candidate.name,
						status: "completed",
						net_pnl: report.net_pnl,
						gross_pnl: report.gross_pnl,
						fees: report.ledger.fees,
						funding: report.ledger.funding,
						fills: report.fills,
						eligible: report.eligible,
						blocked: report.blocked,
						max_drawdown: report.max_drawdown,
						turnover: report.turnover,
						replay_matches: parity.passed,
						decision_grid_sha256: parity.decision_grid_sha256,
						run_id: report.run_id,
						report: path.join(directory, "report.json"),
					};
					registry.append({ state: "completed", id, result });
					reports.push(result);
				} catch (error) {
					const failure = {
						scenario,
						model: candidate.name,
						status: "failed",
						error: error.message,
					};
					registry.append({ state: "failed", id, ...failure });
					reports.push(failure);
				}
			}
		const result = {
			schema_version: 1,
			status: reports.some((r) => r.status === "failed")
				? "failed"
				: "research_only",
			promotion_eligible: false,
			source,
			attempted_variants: reports.length,
			registry_hash: registry.previous,
			reports,
		};
		immutableReport(output, "comparison.json", result);
		return result;
	} finally {
		registry.close();
	}
}

// Folds restart with the same capital. Sum P&L and turnover, and compare the
// worst within-week drawdown; independently restarted folds have no joint equity path.
export function compareWeeks(evaluation) {
	const models = ["trained_ridge", "gbdt_constant", "gbdt_linear"];
	const weeks = [],
		scenarios = ["base", "pessimistic"];
	const totals = Object.fromEntries(
		scenarios.map((s) => [
			s,
			Object.fromEntries(
				models.map((name) => [
					name,
					{ net_pnl: 0n, turnover: 0n, max_drawdown: 0n },
				]),
			),
		]),
	);
	const diff = (left, right) =>
		Object.fromEntries(
			Object.keys(left).map((k) => [k, format(left[k] - right[k])]),
		);
	for (const fold of evaluation.folds) {
		if (fold.end_ms - fold.start_ms !== 604800000) continue;
		const week = {
			start_ms: fold.start_ms,
			end_ms: fold.end_ms,
			scenarios: {},
		};
		let grid;
		for (const scenario of scenarios) {
			const weekly = {};
			for (const model of models) {
				const r = fold.execution?.reports.find(
					(r) => r.scenario === scenario && r.model === model,
				);
				if (
					!r?.replay_matches ||
					!r.decision_grid_sha256 ||
					!r.eligible ||
					(grid && grid !== r.decision_grid_sha256)
				)
					return {
						rule: evaluation.design.comparison_rule,
						status: "unpaired_or_failed_execution",
						weeks,
					};
				grid = r.decision_grid_sha256;
				const metrics = {
					net_pnl: decimal(r.net_pnl),
					turnover: decimal(r.turnover),
					max_drawdown: decimal(r.max_drawdown),
				};
				weekly[model] = metrics;
				const sum = totals[scenario][model];
				sum.net_pnl += metrics.net_pnl;
				sum.turnover += metrics.turnover;
				if (metrics.max_drawdown > sum.max_drawdown)
					sum.max_drawdown = metrics.max_drawdown;
			}
			week.scenarios[scenario] = Object.fromEntries(
				models
					.slice(0, 2)
					.map((name) => [name, diff(weekly.gbdt_linear, weekly[name])]),
			);
		}
		weeks.push({ ...week, decision_grid_sha256: grid });
	}
	const deltas = {};
	let clears = true;
	for (const scenario of scenarios) {
		const linear = totals[scenario].gbdt_linear;
		deltas[scenario] = {};
		for (const name of models.slice(0, 2)) {
			const ref = totals[scenario][name];
			deltas[scenario][name] = diff(linear, ref);
			clears &&=
				linear.net_pnl > 0n &&
				linear.net_pnl > ref.net_pnl &&
				linear.turnover <= ref.turnover &&
				linear.max_drawdown <= ref.max_drawdown;
		}
	}
	const complete =
		weeks.length >= 2 &&
		evaluation.rejected_folds.length === 0 &&
		weeks.length === evaluation.folds.length;
	const observed =
		evaluation.source.execution_model === "recorded-binance-bbo-v1" &&
		!evaluation.source.synthetic;
	return {
		rule: evaluation.design.comparison_rule,
		status: !complete
			? "insufficient_complete_weeks"
			: !observed
				? "fixture_or_proxy"
				: clears
					? "linear_leaf_advantage"
					: "linear_leaf_advantage_unproven",
		weeks,
		aggregate_deltas: deltas,
		promotion_eligible: false,
	};
}
