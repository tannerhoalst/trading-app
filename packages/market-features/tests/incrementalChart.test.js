import test from "node:test";
import assert from "node:assert/strict";
import { IncrementalChart } from "../incrementalChart.js";
import { chartFeatures } from "../chart.js";
import { storedRowToBar } from "../index.js";
import {
	FULL_TRADE_MASK,
	FULL_VENUE_MASK,
	PRICE_HISTORY_MINUTES,
} from "../contract.js";

const start = Date.UTC(2026, 9, 1);
const minute = 60_000;
function row(i) {
	const price = 123 + Math.sin(i / 13);
	const oi = 400 + Math.cos(i / 7);
	return {
		candle_open_time: start / 1000 + i * 60,
		candle: {
			open: price,
			high: price + 2,
			low: price - 2,
			close: price + 1,
			volume: 1 + (i % 11),
		},
		perp_bands: { certified: 63, venues: Array.from({length:6}, () => ({high: price+2, low:price-2, close:price+1, volume: 1+i%11})) },
		open_interest: oi,
		open_interest_ohlc: {
			venue_mask: 47,
			open: oi,
			high: oi,
			low: oi,
			close: oi,
			coverage_complete: true,
		},
		derivatives: { funding_rate: 0.02, funding_venues: FULL_VENUE_MASK },
		trade_delta: {
			universe_mask: 3839,
			perp: price / 10,
			spot: i % 3,
			complete: true,
			finalized: true,
			coverage_mask: FULL_TRADE_MASK,
		},
	};
}
function fixture(timeframe, n) {
	const rows = Array.from({ length: n }, (_, i) => row(i));
	const view = new IncrementalChart(timeframe);
	const minutes = new Map();
	const snapshot = {
		schema_version: 2,
		feature_schema_version: 2,
		symbol: "BTCUSDT",
		through_sequence: 1,
		journal_hash: "fixture",
		as_of_ms: start + (n - 0.5) * minute,
	};
	function verify(indices) {
		const dirty = [];
		for (const i of indices) {
			const time = start + i * minute;
			if (rows[i]) minutes.set(time, storedRowToBar(rows[i]));
			else minutes.delete(time);
			dirty.push(time);
		}
		const times = [...minutes.keys()].sort((a, b) => a - b);
		const latestClosed = times.findLast(
			(time) => time + minute <= snapshot.as_of_ms,
		);
		const expected = chartFeatures(
			{ ...snapshot, rows: rows.filter(Boolean) },
			timeframe,
		);
		const actual = view.update(
			minutes,
			dirty,
			snapshot,
			times.at(-1),
			latestClosed,
		);
		assert.equal(actual.bars.length, expected.bars.length);
		for (let i = 0; i < actual.bars.length; i++)
			assert.deepEqual(actual.bars[i], expected.bars[i], "bar " + i);
		assert.deepEqual({ ...actual, bars: null }, { ...expected, bars: null });
		return view.work;
	}
	verify(rows.keys());
	return { rows, view, snapshot, verify };
}

test("historical repairs match cold replay and avoid unrelated indicators", () => {
	const { rows, view, verify, snapshot } = fixture("1m", 4400);
	const idle = { buckets: 0, oi: 0, cvd: 0, hurst: 0, bands: 0 };
	const before = JSON.stringify(view.display.bars.at(-1));
	snapshot.as_of_ms += 100;
	assert.deepEqual(verify([]), idle);
	rows[173].derivatives.funding_rate = 0.5;
	assert.deepEqual(verify([173]), { ...idle, buckets: 1 });
	for (const i of [0, 25, 4350])
		rows[i].open_interest_ohlc.coverage_complete = false;
	let work = verify([0, 25, 4350]);
	assert.equal(work.cvd + work.bands + work.hurst, 0);
	assert.equal(work.oi, 2880 + 50);
	rows[2879].trade_delta.complete = false;
	work = verify([2879]);
	assert.equal(work.cvd, 1440);
	rows[4022].trade_delta.spot = -17;
	work = verify([4022]);
	assert.equal(work.cvd, rows.length - 4022);
	for (const i of [8, 3900]) rows[i].perp_bands.venues[2].close -= 0.3;
	work = verify([8, 3900]);
	assert.equal(work.bands, 1440 + 500);
	assert.equal(before === JSON.stringify(view.display.bars.at(-1)), false);
	rows[0] = null;
	rows[1998] = null;
	verify([0, 1998]);
	rows[1998] = row(1998);
	verify([1998]);
});

test("five-minute OI levels require a verified closing minute, while changes need the whole candle", () => {
	const { rows, view, verify } = fixture("5m", 15);
	const original = view.display.bars[1].openInterestZScore;
	rows[6].open_interest_ohlc.coverage_complete = false;
	assert.equal(verify([6]).oi, 0);
	let bar = view.display.bars[1];
	assert.equal(bar.openInterestOhlc.coverage_complete, false);
	assert.equal(bar.openInterest, rows[9].open_interest);
	assert.equal(bar.openInterestZScore, original);
	rows[9].open_interest_ohlc.coverage_complete = false;
	verify([9]);
	assert.equal(view.display.bars[1].openInterest, null);
	assert.equal(view.display.bars[1].openInterestZScore, null);
	rows[9] = null;
	verify([9]);
	assert.equal(view.display.bars[1].openInterest, null);
	rows[9] = row(9);
	verify([9]);
	assert.equal(view.display.bars[1].openInterestZScore, original);
});

test("five-minute Hurst respects missing prices and just-closed candles across corrections", () => {
	const { rows, view, snapshot, verify } = fixture("5m", 7300);
	const forming = rows.length - 1;
	const saved = view.display.bars;
	const original = JSON.stringify(saved.at(-1));
	rows[forming].candle.close -= 0.2;
	let work = verify([forming]);
	assert.equal(work.hurst, 0);
	assert.equal(JSON.stringify(saved.at(-1)), original);
	snapshot.as_of_ms += minute;
	work = verify([]);
	assert.equal(work.hurst, 1);
	rows.push(row(forming + 1));
	verify([forming + 1]);
	rows[30] = null;
	verify([30]);
	rows[30] = row(30);
	verify([30]);
	rows[99].candle.close += 0.1;
	work = verify([99]);
	assert.equal(work.hurst, 20);
	// A removed five-minute bucket shifts the indices but later contiguous windows are unchanged.
	for (let i = 0; i < 5; i++) rows[i] = null;
	work = verify([0, 1, 2, 3, 4]);
	assert.equal(work.hurst, 1);
	for (let i = 0; i < 5; i++) rows[i] = row(i);
	verify([0, 1, 2, 3, 4]);
});

test("hidden warmup corrections and retention rollover match a fresh five-minute publication", () => {
	const { rows, snapshot, verify } = fixture("5m", PRICE_HISTORY_MINUTES);
	rows[7019].candle.close += 0.5;
	rows[7019].open_interest_ohlc.coverage_complete = false;
	rows[7019].trade_delta.spot -= 1;
	verify([7019]);
	const next = rows.length;
	rows.push(row(next));
	rows[0] = null;
	snapshot.as_of_ms += minute;
	verify([0, next]);
});

test("empty publications track a moving cutoff and can return to an empty view", () => {
	const { rows, snapshot, verify } = fixture("1m", 0);
	snapshot.as_of_ms += minute * 2;
	verify([]);
	rows[0] = row(0);
	verify([0]);
	rows[0] = null;
	verify([0]);
});

test("legacy six-perp data cannot populate a five-perp chart", () => {
    const { rows, view, verify } = fixture("5m", 10);
    for (const row of rows) {
        delete row.open_interest_ohlc.venue_mask;
        row.oi_five_minute = {open: 999, close: 999};
        delete row.trade_delta.universe_mask;
        row.derivatives.funding_venues = 63;
    }
    verify(rows.keys());
    for (const bar of view.display.bars) {
        assert.equal(bar.openInterest, null);
        assert.equal(bar.fundingRate, null);
        assert.equal(bar.perpDelta, null);
    }
});
