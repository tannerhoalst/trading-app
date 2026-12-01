import test from "node:test";
import assert from "node:assert/strict";
import { chronologicalFolds } from "../evaluate.js";
import design from "../config/btc-study.json" with { type: "json" };
import { compareWeeks } from "../benchmarks.js";
import { DecisionCoverage, validationCoverage } from "../coverage.js";
import { Engine } from "../engine.js";
import { loadConfig } from "../config.js";
import { model, ENTRY_RULE } from "../models.js";
import { featureHash } from "../tape.js";
import { publication, market, START } from "../demo.js";

test("one observed validation day cannot count as a recorded week", () => {
	const origin = design.study_start_ms,
		start = origin + design.train_ms + design.embargo_ms,
		end = start + design.test_ms;
	const samples = (t, n) =>
		Array.from({ length: n }, (_, i) => ({
			at_ms: t + i * 300000,
			label_end_ms: t + (i + 1) * 300000,
		}));
	const rows = [...samples(origin, 1440), ...samples(start, 288)];
	const rejected = [];
	assert.equal(chronologicalFolds(rows, design, rejected).length, 0);
	assert.ok(rejected[0].below_minimum.includes("incomplete_recording_span"));
	const spans = [{ from_ms: origin, to_ms: end }];
	const fullRecording = [];
	assert.equal(
		chronologicalFolds(rows, design, fullRecording, spans).length,
		0,
	);
	assert.ok(
		fullRecording[0].below_minimum.includes("test_segment_label_coverage"),
	);
	const { segments, longest_unlabeled_slots } = fullRecording[0].validation;
	assert.equal(segments.length, 7);
	assert.ok(segments.every((s) => s.scheduled === 288));
	const slot = start + 121000;
	const spread = (n) => [
		...samples(origin, 1440),
		...Array.from({ length: 7 }, (_, i) =>
			samples(slot + i * 86400000, n),
		).flat(),
	];
	assert.ok(longest_unlabeled_slots >= 6 * 288);
	assert.equal(chronologicalFolds(spread(230), design, [], spans).length, 0);
	const [fold] = chronologicalFolds(spread(231), design, [], spans);
	assert.equal(fold.validation.longest_unlabeled_slots, 57);
	assert.ok(fold.validation.segments.every((s) => s.labeled === 231));
	assert.equal(
		chronologicalFolds(
			rows,
			design,
			[],
			[
				{ from_ms: origin, to_ms: start },
				{ from_ms: start + 1, to_ms: end },
			],
		).length,
		0,
	);
});
test("validation counts slots once and carries label gaps across segment boundaries", () => {
	const t = Date.UTC(2026, 0, 1) + 900000;
	const rows = [286, 286, 290].map((i, j) => ({
		at_ms: t + 121000 + i * 300000 + j,
	}));
	const result = validationCoverage(rows, t, t + 291 * 300000);
	assert.deepEqual(
		result.segments.map((s) => [s.scheduled, s.labeled]),
		[
			[288, 1],
			[3, 1],
		],
	);
	assert.equal(result.longest_unlabeled_slots, 286);
	const dense = [...Array(287)].map((_, i) => ({
		at_ms: t + 121000 + i * 300000,
	}));
	assert.equal(
		validationCoverage([...dense, rows[2]], t, t + 291 * 300000)
			.longest_unlabeled_slots,
		3,
	);
	assert.equal(
		validationCoverage([], t, t + 86400000).longest_unlabeled_ms,
		86400000,
	);
});
test("UTC counts distinguish eligibility, executable entry and complete label", () => {
	const c = new DecisionCoverage();
	const t = Date.UTC(2026, 0, 1) + 121000;
	for (let i = 0; i < 3; i++)
		c.record({
			input_cutoff_ms: t + 300000 * i,
			eligible: i > 0,
			entry_quote_id: i > 0 ? "entry" : null,
			accepted: i === 2,
			reasons: i === 0 ? ["warmup"] : [],
			missing_trade_feeds: [],
			coverage: { bands_samples: 1438 + i },
		});
	const [d] = c.daily(t, t + 1200000);
	assert.deepEqual(
		[d.scheduled, d.decisions, d.eligible, d.matched_entry, d.labeled_rows],
		[4, 3, 2, 2, 1],
	);
	assert.deepEqual(d.warmup_samples.bands, { min: 1438, max: 1440 });
});
test("cost hurdle uses both sides and applies only to new exposure", () => {
	function attempt(score, fees, position = 0n) {
		const e = new Engine({
			config: { ...loadConfig(), taker_fee_bps: fees },
			featureArtifact: featureHash(),
			model: model("price_only", {
				weights: [score, 0, 0, 0],
				entry_rule: ENTRY_RULE,
				training: {
					through_ms: 0,
					dataset_sha256: "a".repeat(64),
					design_sha256: "b".repeat(64),
				},
			}),
		});
		try {
			e.consume(market(START));
			e.ledger.position = position;
			e.consume({
				type: "feature",
				id: "f",
				available_at_ms: START + 100,
				publication: publication(START),
			});
			return e.consume({
				type: "clock",
				id: "clock",
				available_at_ms: START + 125,
			});
		} finally {
			e.events.close();
		}
	}
	for (const sign of [-1, 1]) {
		const base = attempt(sign * 0.002, 5);
		assert.equal(base.find((o) => o.kind === "entry_cost_check").clears, true);
		assert.ok(base.some((o) => o.kind === "order_submit"));
		const stress = attempt(sign * 0.002, 10);
		assert.equal(
			stress.find((o) => o.kind === "entry_cost_check").clears,
			false,
		);
		assert.ok(!stress.some((o) => o.kind === "order_submit"));
		const narrow = attempt(sign * 0.00141, 5);
		assert.equal(
			narrow.find((o) => o.kind === "entry_cost_check").clears,
			false,
		);
	}
	const exit = attempt(-0.0008, 10, 100000n);
	assert.ok(exit.some((o) => o.kind === "risk" && o.intent.reduce_only));
	assert.ok(!exit.some((o) => o.kind === "entry_cost_check"));
});
test("weekly selection requires paired forecasts, both scenarios and all planned weeks", () => {
	const names = ["trained_ridge", "gbdt_constant", "gbdt_linear"];
	const reports = ["base", "pessimistic"].flatMap((scenario) =>
		names.map((model, i) => ({
			model,
			scenario,
			eligible: 288,
			replay_matches: true,
			decision_grid_sha256: "same",
			net_pnl: String(i + 1),
			max_drawdown: "2",
			turnover: "200",
		})),
	);
	const week = (i) => ({
		start_ms: i * 604800000,
		end_ms: (i + 1) * 604800000,
		execution: { reports: structuredClone(reports) },
	});
	const evaluation = {
		design,
		folds: [week(0), week(1)],
		rejected_folds: [],
		source: { execution_model: "recorded-binance-bbo-v1" },
	};
	assert.equal(compareWeeks(evaluation).status, "linear_leaf_advantage");
	assert.equal(
		compareWeeks(evaluation).aggregate_deltas.base.trained_ridge.net_pnl,
		"4.000000",
	);
	evaluation.folds[0].execution.reports.at(-1).turnover = "201";
	assert.equal(
		compareWeeks(evaluation).status,
		"linear_leaf_advantage_unproven",
	);
	evaluation.rejected_folds = [{}];
	assert.equal(compareWeeks(evaluation).status, "insufficient_complete_weeks");
	evaluation.folds[0].execution.reports[1].decision_grid_sha256 = "different";
	assert.equal(compareWeeks(evaluation).status, "unpaired_or_failed_execution");
});
test("synthetic heartbeats cannot cover a silent period between two real quotes", async () => {
	const { RecordingCoverage } = await import("../coverage.js");
	const recording = new RecordingCoverage(300000);
	recording.observe({ type: "market", available_at_ms: 300001 });
	recording.observe({
		type: "feature",
		available_at_ms: 600125,
		publication: { through_sequence: 100, durable_available_at_ms: 300005 },
	});
	recording.observe({ type: "clock", available_at_ms: 900000 });
	recording.observe({ type: "market", available_at_ms: 1200000 });
	assert.deepEqual(recording.spans([{ from_ms: 300001, to_ms: 1200001 }]), [
		{ from_ms: 300001, to_ms: 600000 },
		{ from_ms: 1200000, to_ms: 1200001 },
	]);
});
