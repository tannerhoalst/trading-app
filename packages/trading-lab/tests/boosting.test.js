import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { evaluateRows, evaluationDesign } from "../evaluate.js";
import { readAudit } from "../audit.js";
import { compareModels } from "../benchmarks.js";
import { loadConfig } from "../config.js";
import { START, publication, market } from "../demo.js";
import {
	model,
	vector,
	BOOK_PROFILE,
	ARCHIVE_MODE,
	featureSchemas,
} from "../models.js";
import { shadowCoverage } from "../shadowCoverage.js";
import { runShadow, verifyReplay } from "../runtime.js";
import { firstDecision } from "../schedule.js";
import { evaluateArchive } from "../historical.js";
import { fileHash, featureHash, writeTape } from "../tape.js";

const interval = 300000;
function trainingFixture() {
	const start = firstDecision(START);
	const seed = publication(start);
	return Array.from({ length: 1800 }, (_, i) => {
		const at = start + i * interval,
			p = structuredClone(seed);
		const f = p.decision.features;
		f.open = 70000;
		f.close = f.open + 200 * Math.sin(i / 5.2) + 40 * Math.cos(i / 23);
		f.high = Math.max(f.open, f.close) + 30;
		f.low = Math.min(f.open, f.close) - 35;
		f.time = Math.floor(at / interval) * interval - interval;
		p.input_cutoff_ms = at;
		p.published_at_ms = at + 100;
		p.feature_ready_at_ms = at + 50;
		p.served_at_ms = at + 100;
		p.durable_available_at_ms = at - 10;
		p.through_sequence = i + 1;
		const oiOpen = 90000 + i;
		const oiClose = oiOpen + 10 * Math.cos(i / 7);
		Object.assign(f, {
			openInterest: oiClose,
			openInterestOhlc: {
				open: oiOpen,
				high: Math.max(oiOpen, oiClose),
				low: Math.min(oiOpen, oiClose),
				close: oiClose,
				coverage_complete: true,
			},
			openInterestSampleCount: 1440,
			openInterestZScore: Math.cos(i / 10),
			spotDelta: Math.sin(i / 30) * 100,
			spotVolume: 1000,
			perpDelta: Math.cos(i / 7) * 300,
			perpVolume: 8000,
			fundingRate: 0.0001,
			hurstExponent: 0.51,
		});
		Object.assign(f.rollingBands, {
			bandStd: 100,
			upperBand: 70250,
			lowerBand: 69750,
		});
		f.rollingCvd.zScore = Math.sin(i / 20);
		p.decision_book = {
			as_of_ms: at,
			venue: "binance",
			market: "perpetual",
			symbol: "BTCUSDT",
			input_received_ms: at - 10,
			exchange_at_ms: at - 12,
			durable_available_at_ms: at - 5,
			capture_id: "fixture",
			receipt_sha256: "b".repeat(64),
			spread_bps: 1 + (i % 5),
			normalized_ofi_30s: Math.sin(i / 17),
		};
		const x = vector(p, "aggregate_relative_book");
		return {
			at_ms: at + 100,
			label_end_ms: at + interval + 300,
			x,
			y: 0.005 + x[0] ** 2 + 0.1 * Math.abs(x[0]),
			publication: p,
		};
	});
}
async function recordShadow(
	root,
	p,
	artifact,
	{ quoteFailure = false, wrongSlot = false } = {},
) {
	let now = p.input_cutoff_ms + 200;
	const clock = {
		now: () => now,
		monotonic: () => now,
		sleep: async (ms) => {
			now += ms;
		},
	};
	const quote = {
		...market(now, 70000, "1.0", "book:fixture:1"),
		liquidity: "observed_best_bid_ask",
		capture_id: "fixture",
		gap_count: 0,
	};
	const calls = [];
	const request = async (url) => {
		calls.push(url.href);
		if (url.pathname.endsWith("/quote"))
			return { ok: !quoteFailure, status: 503, json: async () => quote };
		assert.equal(url.searchParams.get("include_orderbook"), "true");
		assert.equal(
			Number(url.searchParams.get("scheduled_at_ms")),
			p.input_cutoff_ms,
		);
		return {
			ok: true,
			json: async () => ({
				...p,
				input_cutoff_ms: p.input_cutoff_ms + Number(wrongSlot),
			}),
		};
	};
	const config = { ...loadConfig(), mode: "shadow" };
	await runShadow({
		api: "http://localhost",
		output: root,
		artifact,
		config,
		seconds: wrongSlot ? 4 : 1,
		clock,
		request,
		interval_ms: 100,
	});
	assert.ok(calls.length);
	assert.equal(verifyReplay(root).passed, true);
	return [...readAudit(root)].map((r) => r.payload);
}

test("native boosters, serialized models, cost scenarios and shadow share the same forecasts", async () => {
	const rows = trainingFixture();
	const design = {
		feature_profile: "aggregate_relative_book",
		train_ms: 1450 * interval,
		test_ms: 300 * interval,
		embargo_ms: interval,
		holdout_start_ms: rows[1770].at_ms,
	};
	const evaluation = evaluateRows(rows, design);
	assert.equal(evaluation.folds.length, 1);
	const fold = evaluation.folds[0],
		names = ["trained_ridge", "gbdt_constant", "gbdt_linear"];
	assert.deepEqual(Object.keys(fold.models), names);
	assert.ok(fold.test_rows >= 288);
	assert.ok(fold.trained_through_ms < fold.start_ms - design.embargo_ms);
	assert.ok(fold.metrics.gbdt_linear.native_max_absolute_error < 1e-12);
	assert.ok(fold.metrics.gbdt_constant.native_max_absolute_error < 1e-12);
	function hasSlope(node) {
		return node.left
			? hasSlope(node.left) || hasSlope(node.right)
			: node.coefficients.some((x) => x !== 0);
	}
	assert.ok(fold.models.gbdt_linear.booster.trees.some(hasSlope));
	const artifact = fold.models.gbdt_linear;
	const corrupt = structuredClone(artifact);
	corrupt.booster.trees[0] = {
		count: 1,
		intercept: 0,
		features: [],
		coefficients: [],
	};
	assert.throws(() => model(corrupt.name, corrupt), /leaf evidence/);
	const heldOut = rows.find((r) => r.at_ms >= design.holdout_start_ms);
	heldOut.y = 1e20;
	assert.deepEqual(evaluateRows(rows, design), evaluation);
	const prediction = fold.predictions[0],
		p = rows.find((r) => r.at_ms === prediction.at_ms).publication;
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "btc-model-parity-"));
	try {
		const tape = path.join(dir, "tape"),
			at = p.input_cutoff_ms;
		await writeTape(
			tape,
			[
				market(at),
				{
					id: "feature:" + at,
					type: "feature",
					available_at_ms: at + 100,
					publication: p,
				},
				market(at + 300),
			],
			{ synthetic: true },
		);
		const comparison = await compareModels({
			tape,
			output: dir,
			config: loadConfig(),
			trainedArtifacts: fold.models,
		});
		assert.equal(comparison.status, "research_only");
		for (const name of names)
			for (const scenario of ["base", "pessimistic"]) {
				const run = path.join(dir, scenario + "-" + name);
				const decision = [...readAudit(run)]
					.flatMap((r) => r.payload.outputs)
					.find((o) => o.kind === "decision");
				assert.equal(decision.forecast.score, prediction.forecasts[name]);
			}
		const records = await recordShadow(path.join(dir, "shadow"), p, artifact);
		assert.equal(records.filter((r) => r.input.type === "feature").length, 1);
		const shadowDir = path.join(dir, "shadow");
		const report = shadowCoverage(shadowDir);
		const [coverage] = report.utc_daily_coverage;
		assert.equal(report.utc_hourly_coverage[0].published, 1);
		assert.equal(report.first_matched_label, null);
		assert.throws(
			() =>
				shadowCoverage(shadowDir, {
					from_ms: report.observed_from_ms - 1,
					to_ms: report.observed_to_ms,
				}),
			/does not span/,
		);
		const clipped = shadowCoverage(shadowDir, {
			from_ms: report.observed_from_ms + 1,
			to_ms: report.observed_to_ms,
		});
		assert.equal(clipped.utc_hourly_coverage[0].published, 0);
		assert.deepEqual(
			[
				coverage.scheduled,
				coverage.published,
				coverage.decisions,
				coverage.eligible,
			],
			[1, 1, 1, 1],
		);
		assert.equal(records.filter((r) => r.input.type === "market").length, 1);
		const outputs = records.flatMap((r) => r.outputs);
		assert.equal(
			outputs.find((o) => o.kind === "decision").forecast.score,
			prediction.forecasts.gbdt_linear,
		);
		assert.equal(outputs.find((o) => o.kind === "risk").verdict.approved, true);
		const failed = await recordShadow(path.join(dir, "offline"), p, artifact, {
			quoteFailure: true,
		});
		assert.ok(
			failed
				.flatMap((r) => r.outputs)
				.find((o) => o.kind === "risk")
				.verdict.reasons.includes("stale_execution_market"),
		);
		const missed = await recordShadow(path.join(dir, "missed"), p, artifact, {
			wrongSlot: true,
		});
		assert.ok(missed.some((r) => r.input.missed_slot_ms === at));
		assert.ok(!missed.some((r) => r.input.type === "feature"));
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
});
test("sparse folds cannot fit a boosted model or weaken the study gates", () => {
	const rows = trainingFixture().filter((_, i) => i % 5 === 0);
	const design = {
		feature_profile: "aggregate_relative_book",
		train_ms: 1450 * interval,
		test_ms: 300 * interval,
		embargo_ms: interval,
		holdout_start_ms: rows.at(-1).at_ms,
	};
	const report = evaluateRows(rows, design);
	assert.equal(report.status, "insufficient_data");
	assert.ok(report.rejected_folds[0].below_minimum.includes("train_rows"));
	assert.ok(report.rejected_folds[0].below_minimum.includes("test_rows"));
	assert.throws(
		() => evaluationDesign({ ...design, evidence: { min_leaf_rows: 1 } }),
		/evidence minimum/,
	);
});

test("historical evaluator pins the 13-column archive and trains only admitted pre-holdout rows", async () => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "btc-archive-fit-"));
	try {
		const rows = trainingFixture().map((row) => {
			const p = row.publication,
				b = p.decision_book;
			p.availability_mode = ARCHIVE_MODE;
			p.archive_contiguous_bars = 1440;
			p.archive_minutes_sha256 = "c".repeat(64);
			p.decision_book = {
				...b,
				availability_mode: ARCHIVE_MODE,
				source_sha256: b.receipt_sha256,
				provider_received_at_ms: b.durable_available_at_ms,
			};
			delete p.decision_book.receipt_sha256;
			delete p.decision_book.durable_available_at_ms;
			delete p.decision_book.capture_id;
			p.decision.features.priceVerified = true;
			return { ...row, accepted: true };
		});
		const file = path.join(dir, "decisions.jsonl"),
			sources = path.join(dir, "minute-sources.jsonl");
		fs.writeFileSync(
			file,
			rows.map((r) => JSON.stringify(r)).join("\n") + "\n",
		);
		fs.writeFileSync(sources, "");
		const start = rows[0].at_ms,
			end = rows.at(-1).label_end_ms;
		const manifest = {
			schema_version: 1,
			profile: BOOK_PROFILE,
			availability_mode: ARCHIVE_MODE,
			columns: featureSchemas[BOOK_PROFILE],
			feature_artifact_sha256: featureHash(),
			minutes_sha256: "c".repeat(64),
			decisions_sha256: await fileHash(file),
			minute_sources_sha256: await fileHash(sources),
			recording_spans: [{ from_ms: start, to_ms: end }],
		};
		fs.writeFileSync(path.join(dir, "manifest.json"), JSON.stringify(manifest));
		const design = {
			study_start_ms: start,
			train_ms: 1450 * interval,
			test_ms: 300 * interval,
			embargo_ms: interval,
			horizon_ms: interval,
			holdout_start_ms: rows[1770].at_ms,
			feature_profile: BOOK_PROFILE,
		};
		const output = path.join(dir, "fit");
		const result = await evaluateArchive(dir, output, design);
		assert.equal(result.trained_folds, 1);
		const fitted = JSON.parse(
			fs.readFileSync(path.join(output, "fold-1", "gbdt_linear.json")),
		);
		assert.deepEqual(fitted.columns, featureSchemas[BOOK_PROFILE]);
		assert.equal(fitted.training.availability_mode, ARCHIVE_MODE);
		fs.appendFileSync(file, "\n");
		await assert.rejects(
			() => evaluateArchive(dir, path.join(dir, "corrupt"), design),
			/checksum/,
		);
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
});
