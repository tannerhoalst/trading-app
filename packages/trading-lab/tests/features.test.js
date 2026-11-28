import test from "node:test";
import assert from "node:assert/strict";
import {
	decisionFromSnapshot,
	decisionVector,
} from "../../market-features/index.js";
import { REQUIRED_FEEDS } from "../../market-features/contract.js";
import { Engine } from "../engine.js";
import { loadConfig } from "../config.js";
import { model } from "../models.js";
import { featureHash } from "../tape.js";
import { START, market, publication } from "../demo.js";
import { labeledRows } from "../evaluate.js";

test("a complete shared-engine snapshot is admitted without a separate frontend feature implementation", () => {
	const rows = Array.from({ length: 7200 }, (_, i) => {
		const p = 70000 + (i % 10);
		return {
			candle_open_time: START / 1000 - (7200 - i) * 60,
			candle: { open: p, close: p, high: p + 1, low: p - 1, volume: 1 },
			perp_bands: { certified: 63, venues: Array.from({length: 6}, () => ({high:p+1, low:p-1, close:p, volume:1})) },
			open_interest: 100,
			open_interest_ohlc: {
				open: 100,
				high: 100,
				low: 100,
				close: 100,
				coverage_complete: true,
			},
			derivatives: { funding_rate: 0.0001, funding_venues: 63 },
			trade_delta: {
				perp: 10,
				spot: 5,
				perp_volume: 20,
				spot_volume: 10,
				complete: true,
				finalized: true,
				coverage_mask: 4095,
				trade_count: 1,
			},
		};
	});
	const snapshot = {
		schema_version: 2,
		feature_schema_version: 2,
		symbol: "BTCUSDT",
		as_of_ms: START,
		available_through_ms: START,
		through_sequence: 1,
		journal_hash: "a".repeat(64),
		rows,
		feed_health: REQUIRED_FEEDS.map((key) => ({
			key,
			received_at_ms: START,
			connected: true,
		})),
	};
	const decision = decisionVector(decisionFromSnapshot(snapshot, "5m"));
	assert.equal(
		decision.eligibility.eligible_for_decision,
		true,
		JSON.stringify(decision.eligibility.reasons),
	);
	const p = {
		...publication(START),
		through_sequence: 1,
		decision,
		eligibility: decision.eligibility,
	};
	const e = new Engine({
		config: loadConfig(),
		model: model("passive"),
		featureArtifact: featureHash(),
	});
	e.consume(market(START, 70009));
	e.consume({
		id: "shared-feature",
		type: "feature",
		available_at_ms: START + 100,
		publication: p,
	});
	e.consume(market(START + 300, 70009));
	assert.equal(e.stats.eligible, 1);
	assert.equal(e.stats.fills, 1);
});
test("flat-price labels have no directional signal while both directions retain trading costs", () => {
	const events = [
		market(START),
		{
			id: "feature",
			type: "feature",
			available_at_ms: START + 100,
			publication: publication(START),
		},
		market(START + 300),
		market(START + 300300),
	];
	const rows = labeledRows(events);
	assert.equal(rows.length, 1);
	assert.equal(rows[0].y, 0);
	assert.ok(rows[0].net_long < 0);
	assert.ok(rows[0].net_short < 0);
	assert.equal(rows[0].label_end_ms, START + 300300);
});

test("labels reject invalid horizons, stale quotes and entries after order expiry", () => {
	const feature = {
		id: "f",
		type: "feature",
		available_at_ms: START + 100,
		publication: publication(START),
	};
	assert.throws(() => labeledRows([], { horizon_ms: -1 }), /horizon/);
	assert.deepEqual(
		labeledRows([feature, market(START + 10000), market(START + 310000)]),
		[],
	);
	const stale = { ...market(START + 3000), exchange_at_ms: START + 300 };
	assert.deepEqual(labeledRows([feature, stale, market(START + 303000)]), []);
	assert.deepEqual(
		labeledRows([feature, market(START + 300), market(START + 400000)]),
		[],
	);
});
