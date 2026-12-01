import test from "node:test";
import assert from "node:assert/strict";
import {
	decisionFromSnapshot,
	decisionVector,
} from "../../market-features/index.js";
import { REQUIRED_FEEDS } from "../../market-features/contract.js";
import { Engine, publicationEligibility } from "../engine.js";
import { loadConfig } from "../config.js";
import { featureSchemas, model, vector } from "../models.js";
import { featureHash } from "../tape.js";
import { START, market, publication } from "../demo.js";
import { labeledRows } from "../evaluate.js";

test("a complete shared-engine snapshot is admitted without a separate frontend feature implementation", () => {
	const rows = Array.from({ length: 7200 }, (_, i) => {
		const p = 70000 + (i % 10);
		return {
			candle_open_time: START / 1000 - (7200 - i) * 60,
			candle: { open: p, close: p, high: p + 1, low: p - 1, volume: 1 },
			perp_bands: {
				certified: 63,
				venues: Array.from({ length: 6 }, () => ({
					high: p + 1,
					low: p - 1,
					close: p,
					volume: 1,
				})),
			},
			open_interest: 100,
			open_interest_ohlc: {
				venue_mask: 47,
				open: 100,
				high: 100,
				low: 100,
				close: 100,
				coverage_complete: true,
			},
			derivatives: { funding_rate: 0.0001, funding_venues: 47 },
			trade_delta: {
				universe_mask: 3839,
				perp: 10,
				spot: 5,
				perp_volume: 20,
				spot_volume: 10,
				complete: true,
				finalized: true,
				coverage_mask: 3839,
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
		model: model("passive", { profile: "aggregate_relative_v2" }),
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
		market(START + 300450),
	];
	const rows = labeledRows(events);
	assert.equal(rows.length, 1);
	assert.equal(rows[0].y, 0);
	assert.ok(rows[0].net_long < 0);
	assert.ok(rows[0].net_short < 0);
	assert.equal(rows[0].label_end_ms, START + 300450);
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

test("label and simulated fill agree across transport, acknowledgement and expiry boundaries", () => {
	const p = publication(START),
		t = START + 100;
	const feature = {
		id: "decision",
		type: "feature",
		available_at_ms: t,
		publication: p,
	};
	const entry = { ...market(t + 160), exchange_at_ms: t + 135 };
	const exit = { ...market(t + 300300), exchange_at_ms: t + 300265 };
	const events = [market(START), feature, entry, exit];
	const engine = new Engine({
		config: loadConfig(),
		model: model("passive"),
		featureArtifact: featureHash(),
	});
	for (const event of events) engine.consume(event);
	assert.equal(engine.stats.fills, 1);
	assert.equal(labeledRows(events)[0].entry_quote_id, entry.id);
	const disconnect = {
		id: "gap",
		type: "disconnect",
		available_at_ms: t + 200,
	};
	assert.deepEqual(labeledRows([feature, entry, disconnect, exit]), []);
	const expiry = market(t + 5025);
	assert.deepEqual(labeledRows([feature, expiry, market(t + 305200)]), []);
});

test("aggregate research uses observed values, rejects missing inputs and pins fitted scaling", () => {
	const p = publication(START),
		f = p.decision.features;
	Object.assign(f, {
		openInterest: 200,
		openInterestOhlc: { open: 190, close: 200, coverage_complete: true },
		openInterestZScore: 2,
		openInterestSampleCount: 1440,
		tradeCount: 12,
		fundingRate: 0.001,
		hurstExponent: 0.52,
	});
	f.rollingCvd.zScore = -1;
	assert.deepEqual(
		vector(p, "aggregate").slice(3),
		[200, 10, 2, -1, 12, 0.001, 0.52],
	);
	assert.equal(
		publicationEligibility(p, START + 125, 3000, "aggregate").eligible,
		true,
	);
	const n = featureSchemas.aggregate.length,
		weights = Array(n + 1).fill(0),
		scaling = { mean: Array(n).fill(0), scale: Array(n).fill(1) };
	weights[4] = 1;
	scaling.scale[3] = 2;
	const candidate = model("price_only", {
		profile: "aggregate",
		weights,
		scaling,
	});
	weights[4] = 0;
	scaling.scale[3] = 1;
	assert.equal(candidate.predict(p).score, 100);
	assert.equal(model("price_only", candidate.artifact).predict(p).score, 100);
	f.rollingBands.vwap = null;
	f.openInterestSampleCount = 1439;
	const verdict = publicationEligibility(p, START + 125, 3000, "aggregate");
	assert.ok(
		verdict.reasons.includes("missing_feature:close_vwap_log_distance"),
	);
	assert.ok(verdict.reasons.includes("missing_feature:oi_zscore"));
});
function relativePublication() {
	const p = publication(START, 102, 100);
	const f = p.decision.features;
	Object.assign(f, {
		low: 99,
		high: 103,
		openInterest: 1010,
		openInterestOhlc: {
			open: 1000,
			high: 1015,
			low: 997,
			close: 1010,
			coverage_complete: true,
		},
		tradeCount: 2,
		openInterestZScore: -1.2,
		openInterestSampleCount: 1440,
		spotDelta: -60,
		spotVolume: 100,
		perpDelta: 204,
		perpVolume: 1020,
		fundingRate: -0.0001,
		hurstExponent: 0.48,
	});
	Object.assign(f.rollingBands, {
		vwap: 100,
		bandStd: 2,
		upperBand: 105,
		lowerBand: 95,
	});
	f.rollingCvd.zScore = 1.6;
	return p;
}

test("relative inputs preserve units, price and market-size invariance, and distinct band information", () => {
	const p = relativePublication();
	const profile = "aggregate_relative_v2";
	const expected = [
		Math.log(1.02),
		4 / 102,
		1,
		0.1,
		-1.2,
		1,
		1.6,
		-0.6,
		0.2,
		-0.0001,
		0.48,
	];
	assert.deepEqual(vector(p, profile), expected);
	const events = [
		market(START, 102),
		{ id: "f", type: "feature", available_at_ms: START + 100, publication: p },
		market(START + 300, 102),
		market(START + 300450, 102),
	];
	const [recorded] = labeledRows(events, { feature_profile: profile });
	assert.deepEqual(recorded.x, expected);
	assert.equal(
		publicationEligibility(p, START + 125, 3000, profile).eligible,
		true,
	);
	for (const name of ["mean_reversion", "ensemble"])
		assert.equal(
			model(name, { profile }).predict(p).score,
			model(name, { profile: "aggregate" }).predict(p).score,
		);
	const f = structuredClone(p).decision.features;
	for (const field of ["open", "high", "low", "close"]) {
		f[field] *= 10;
		f.openInterestOhlc[field] *= 2;
	}
	f.openInterest *= 2;
	for (const field of ["vwap", "bandStd", "upperBand", "lowerBand"])
		f.rollingBands[field] *= 10;
	for (const field of ["perpVolume", "spotVolume", "perpDelta", "spotDelta"])
		f[field] *= 20;
	assert.deepEqual(vector({ decision: { features: f } }, profile), expected);

	f.close = 1010;
	Object.assign(f.rollingBands, {
		bandStd: 10,
		upperBand: 1025,
		lowerBand: 975,
	});
	const narrower = vector({ decision: { features: f } }, profile);
	assert.equal(narrower[2], expected[2]);
	assert.equal(narrower[3], 0.05);
});

test("the active study drops only turnover and archived weights still address their original columns", () => {
	const p = relativePublication();
	const current = "aggregate_relative_v2",
		previous = "aggregate_relative";
	const previousColumns = featureSchemas[previous];
	const turnover = previousColumns.indexOf("perp_turnover_to_oi");
	assert.equal(turnover, 9);
	assert.deepEqual(
		featureSchemas[current],
		previousColumns.filter((_, i) => i !== turnover),
	);
	const weights = Array(previousColumns.length + 1).fill(0);
	weights[1 + turnover] = 1;
	const archived = model("price_only", { profile: previous, weights }).artifact;
	const restored = model(archived.name, JSON.parse(JSON.stringify(archived)));
	const before = vector(p, current);
	assert.equal(restored.predict(p).score, 0.01);
	p.decision.features.perpVolume *= 2;
	p.decision.features.perpDelta *= 2;
	assert.equal(restored.predict(p).score, 0.02);
	assert.deepEqual(vector(p, current), before);
});
test("relative inputs distinguish a genuine zero from missing or uncertified evidence", () => {
	const profile = "aggregate_relative_v2";
	const p = relativePublication(),
		f = p.decision.features;
	f.spotDelta = 0;
	f.openInterest = f.openInterestOhlc.close = 990;
	f.openInterestOhlc.low = 990;
	assert.equal(vector(p, profile)[7], 0);
	assert.equal(vector(p, profile)[5], -1);
	Object.assign(f.rollingBands, { bandStd: 0, upperBand: 100, lowerBand: 100 });
	f.spotVolume = 0;
	f.perpDelta = f.perpVolume + 1;
	f.openInterestOhlc.open = 0;
	assert.deepEqual(vector(p, profile).slice(4, 6), [-1.2, null]);
	f.openInterestSampleCount = 1439;
	const verdict = publicationEligibility(p, START + 125, 3000, profile);
	assert.equal(verdict.eligible, false);
	for (const column of [
		"close_vwap_zscore",
		"oi_zscore",
		"spot_signed_volume_fraction",
		"perp_signed_volume_fraction",
	])
		assert.ok(verdict.reasons.includes("missing_feature:" + column));
	assert.equal(vector(p, profile)[3], 0);
	f.rollingBands.partial = true;
	f.rollingCvd.partial = true;
	f.deltaFinalized = false;
	assert.deepEqual(vector(p, profile).slice(2, 9), Array(7).fill(null));
});
test("event identity survives spilling the in-memory index", async () => {
	const { EventIndex } = await import("../eventIndex.js");
	const index = new EventIndex(2);
	try {
		for (let i = 0; i < 6; i++) index.set("id" + i, "digest" + i);
		assert.equal(index.get("id0"), "digest0");
		assert.equal(index.get("id5"), "digest5");
		assert.equal(index.has("missing"), false);
	} finally {
		index.close();
	}
});
