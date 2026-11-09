import path from "node:path";
import { Audit, immutableReport } from "./audit.js";
import { validateConfig } from "./config.js";
import { MODEL_NAMES } from "./models.js";
import { runReplay, verifyReplay } from "./runtime.js";
import { verifyTape } from "./tape.js";
export async function compareModels({
	tape,
	output,
	config,
	trainedArtifact = null,
}) {
	const source = await verifyTape(tape),
		reports = [];
	const candidates = MODEL_NAMES.map((name) => ({ name, artifact: null }));
	if (trainedArtifact)
		candidates.push({ name: "trained_ridge", artifact: trainedArtifact });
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
