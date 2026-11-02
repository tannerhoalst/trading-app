import test from 'node:test';
import assert from 'node:assert/strict';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { rollingCvd } from '../src/lib/indicators/rollingCvd.js';

const start = Date.UTC(2026, 9, 1);
const row = (minute, price = 100, delta = 1) => ({
	candle_open_time: start + minute * 60_000,
	candle: { open: price, high: price, low: price, close: price, volume: 1 },
	trade_delta: { perp: delta, spot: 0, complete: true }
});
const history = (...rows) => ({ type: 'historical', data: rows });
const candle = (minute, price) => ({
	type: 'candle',
	time: start + minute * 60_000,
	...row(minute, price).candle
});
const delta = (minute, value) => ({
	type: 'cvd',
	time: start + minute * 60_000,
	trade_delta: { perp: value, spot: 0, complete: true }
});

test('new history replaces old history while preserving actual live fields', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyMessage(history(row(0), row(1)));
	store.applyMessage(candle(1, 120));
	store.applyMessage(history(row(0, 110, 10), row(1, 105, 3)));
	assert.equal(store.bars[0].close, 110);
	assert.equal(store.bars[0].perpDelta, 10);
	assert.equal(store.bars[1].close, 120);
	assert.equal(store.bars[1].perpDelta, 3);
	store.applyMessage(delta(1, 8));
	store.applyMessage(history(row(1, 105, 2)));
	assert.equal(store.bars[1].perpDelta, 8);
});

test('reconnect history replaces preceding live state but new connection updates win', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyMessage(candle(0, 120));
	store.beginConnection();
	store.applyMessage(candle(1, 130));
	store.applyMessage(history(row(0, 110), row(1, 115)));
	assert.deepEqual(
		store.bars.map((bar) => bar.close),
		[110, 130]
	);
});

test('late corrections replace the correct bucket, including shrinking highs and absolute deltas', () => {
	const store = new MarketDataStore();
	store.applyMessage(history(...Array.from({ length: 10 }, (_, i) => row(i))));
	let change = store.applyMessage(candle(0, 150));
	assert.equal(change.bars[0].time, start);
	assert.equal(change.bars[0].high, 150);
	change = store.applyMessage(candle(0, 105));
	assert.equal(change.bars[0].high, 105);
	store.applyMessage(delta(0, 8));
	store.applyMessage(delta(0, 8));
	assert.equal(store.bars[0].perpDelta, 12);
	assert.equal(store.bars[1].perpDelta, 5);
	const scores = rollingCvd(store.bars);
	assert.equal(scores[0].difference, 12);
	assert.equal(scores[0].score, 0); // A single observed imbalance has a flat range.
	assert.equal(scores[1].difference, 17);
	assert.equal(scores[1].score, 1);
	store.setTimeframe('1m');
	assert.equal(store.bars[0].high, 105);
});

test('pending indicators expire, remain bounded, and are consumed exactly once', () => {
	let now = 0;
	const store = new MarketDataStore({ now: () => now, pendingTtlMs: 100, maxPending: 2 });
	store.setTimeframe('1m');
	store.applyMessage(delta(0, 9));
	now = 101;
	store.applyMessage(history(row(0, 100, 2)));
	assert.equal(store.bars[0].perpDelta, 2);
	store.applyMessage(delta(1, 7));
	store.applyMessage(candle(1, 100));
	assert.equal(store.bars[1].perpDelta, 7);
	assert.equal(store.pending.size, 0);
	store.applyMessage(delta(10, 1));
	store.applyMessage(delta(11, 1));
	store.applyMessage(delta(12, 1));
	assert.equal(store.pending.size, 2);
	assert.equal(store.pending.has(start + 10 * 60_000), false);
});

test('retention trims old candles and partially retained aggregate buckets together', () => {
	const store = new MarketDataStore({ maxMinutes: 3 });
	store.applyMessage(history(...Array.from({ length: 5 }, (_, i) => row(i))));
	assert.equal(store.minutes.size, 3);
	assert.equal(store.bars[0].perpDelta, 3);
	store.applyMessage(candle(5, 110));
	assert.equal(store.minutes.size, 3);
	assert.equal(store.bars[0].perpDelta, 2);
	assert.equal(store.applyMessage(candle(0, 100)), null);
});

test('malformed history is rejected atomically and unknown messages do not buffer data', () => {
	const store = new MarketDataStore();
	store.applyMessage(history(row(0)));
	assert.throws(
		() => store.applyMessage(history(row(1), { candle_open_time: start })),
		/Missing candle/
	);
	assert.equal(store.minutes.size, 1);
	assert.equal(store.applyMessage({ type: 'new_unknown_type' }), null);
	assert.throws(() => store.applyMessage({ ...candle(0, 100), time: start + 1 }), /aligned/);
	assert.equal(store.pending.size, 0);
});

test('tape counts survive history, absolute live corrections, refreshes and timeframe changes', () => {
	const store = new MarketDataStore();
	const rows = [10, 20, 0, null, 30, 40].map((count, i) => ({
		...row(i),
		trade_delta: { perp: 1, spot: 0, trade_count: count }
	}));
	store.applyMessage(history(...rows));
	assert.deepEqual(
		store.bars.map((bar) => bar.tradeCount),
		[60, 40]
	);
	const update = { ...delta(0, 1), trade_delta: { perp: 1, spot: 0, trade_count: 15 } };
	store.applyMessage(update);
	store.applyMessage(update);
	store.applyMessage(history(...rows));
	assert.deepEqual(
		store.bars.map((bar) => bar.tradeCount),
		[65, 40]
	);
	store.setTimeframe('1m');
	assert.deepEqual(
		store.bars.map((bar) => bar.tradeCount),
		[15, 20, 0, null, 30, 40]
	);
	store.beginConnection();
	store.applyMessage(history(...rows));
	assert.equal(store.bars[0].tradeCount, 10);
});

test('hidden price history fully warms every displayed 5m band across all bucket alignments', () => {
	const displayMinutes = 14 * 24 * 60,
		retainedMinutes = 21 * 24 * 60 + 5;
	for (let alignment = 0; alignment < 5; alignment++) {
		const store = new MarketDataStore();
		const rows = Array.from({ length: retainedMinutes }, (_, i) =>
			row(i + alignment, 100 + (Math.floor((i + alignment) / 5) % 7))
		);
		store.applyHistory(rows);
		const bars = store.bars;
		assert.equal(store.minutes.size, retainedMinutes);
		assert.equal(
			bars[0].time,
			Math.floor((start + (retainedMinutes + alignment - displayMinutes) * 60000) / 300000) * 300000
		);
		assert.ok(bars.length >= 4032 && bars.length <= 4033);
		assert.ok(
			bars.every(
				(b) =>
					b.rollingBands.windowCount === 2016 &&
					b.rollingBands.sampleCount === 2016 &&
					!b.rollingBands.partial
			)
		);
		// Independent calculation for the oldest plotted band, including its hidden 1,439 predecessors.
		const first = bars[0].time;
		const window = rows.filter(
			(r) => r.candle_open_time >= first - 2015 * 300000 && r.candle_open_time < first + 300000
		);
		let total = 0,
			weight = 0;
		for (const r of window) {
			total += r.candle.close * r.candle.volume;
			weight += r.candle.volume;
		}
		const mean = total / weight;
		const variance =
			window.reduce((sum, r) => sum + r.candle.volume * (r.candle.close - mean) ** 2, 0) / weight;
		assert.ok(Math.abs(bars[0].rollingBands.vwap - mean) < 1e-9);
		assert.ok(Math.abs(bars[0].rollingBands.bandStd - Math.sqrt(variance)) < 1e-9);
		const before = bars[0].rollingBands.vwap;
		// A correction in the hidden prefix must refresh displayed band values.
		const correctedMinute = (first - start) / 60000 - 5;
		const change = store.applyMessage(candle(correctedMinute, 150));
		assert.equal(change.kind, 'replace');
		assert.notEqual(store.bars[0].rollingBands.vwap, before);
		// Late non-price observations in warmup history must stay outside the chart.
		store.applyMessage({ type: 'oi', time: first - 300000, value: 100 });
		assert.equal(store.bars[0].time, first);
		// Rolling retention/live updates never expose or discard the required hidden window.
		for (let i = 0; i < 5; i++) store.applyMessage(candle(retainedMinutes + alignment + i, 110));
		assert.ok(
			store.bars.every((b) => b.rollingBands.sampleCount === 2016 && !b.rollingBands.partial)
		);
		assert.equal(store.minutes.size, retainedMinutes);
		store.setTimeframe('1m');
		assert.equal(store.bars.length, displayMinutes);
		store.setTimeframe('5m');
		assert.ok(
			store.bars.every((b) => b.rollingBands.sampleCount === 2016 && !b.rollingBands.partial)
		);
	}
});

test('display advances after fourteen days even when the hidden price buffer is not full', () => {
	const store = new MarketDataStore();
	const count = 14 * 24 * 60;
	store.applyHistory(Array.from({ length: count }, (_, i) => row(i, 100 + (i % 5))));
	const first = store.bars[0].time;
	for (let i = 0; i < 5; i++) store.applyMessage(candle(count + i, 105));
	assert.equal(store.bars[0].time, first + 300000);
	assert.equal(store.bars.length, 4032);
	assert.equal(store.minutes.size, count + 5);
});

test('hidden CVD context warms every displayed 5m score, survives corrections and reaches the renderer', async () => {
	const { aggregateCandles } = await import('../src/lib/market/timeframes.js');
	const { DataSeries } = await import('../src/lib/chart/core/DataSeries.js');
	const { OpenInterestCvdRenderer } =
		await import('../src/lib/chart/renderers/OpenInterestCvdRenderer.js');
	const count = 21 * 24 * 60 + 5;
	for (let alignment = 0; alignment < 5; alignment++) {
		const store = new MarketDataStore();
		const rows = Array.from({ length: count }, (_, i) =>
			row(i + alignment, 100, (Math.floor((i + alignment) / 5) % 11) - 5)
		);
		store.applyHistory(rows);
		const expected = () =>
			rollingCvd(
				aggregateCandles(
					[...store.minutes.values()].sort((a, b) => a.time - b.time),
					store.timeframe
				)
			).filter((r) => r.time >= store.displayStart);
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
		assert.ok(
			store.bars.every(
				(b) =>
					b.rollingCvd.windowCount === 2016 &&
					b.rollingCvd.sampleCount === 2016 &&
					!b.rollingCvd.partial
			)
		);
		const first = store.bars[0];
		assert.notEqual(first.rollingCvd.score, 0); // Display-only normalization would incorrectly start neutral.
		assert.equal(rollingCvd(store.bars)[0].score, 0);
		// Independently normalize the first displayed value using the hidden seven-day delta path.
		const window = aggregateCandles([...store.minutes.values()], '5m').filter(
			(b) => b.time >= first.time - 2015 * 300000 && b.time <= first.time
		);
		let sum = 0;
		const path = window.map((b) => (sum += b.perpDelta - b.spotDelta));
		const mean = path.reduce((sum, value) => sum + value, 0) / path.length;
		const std = Math.sqrt(path.reduce((sum, value) => sum + (value - mean) ** 2, 0) / path.length);
		const expectedScore = (path.at(-1) - mean) / std;
		assert.ok(Math.abs(first.rollingCvd.score - expectedScore) < 1e-9);
		const prior = first.rollingCvd.score;
		const hiddenMinute = (first.time - start) / 60000 - 5;
		assert.equal(store.applyMessage(delta(hiddenMinute, 1e6)).kind, 'replace');
		assert.notEqual(store.bars[0].rollingCvd.score, prior);
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
		// Displayed historical corrections must refresh subsequent scores, not only their own bucket.
		assert.equal(store.applyMessage(delta(hiddenMinute + 10, -1e6)).kind, 'replace');
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
		const series = new DataSeries();
		series.loadBars(store.bars);
		const renderer = new OpenInterestCvdRenderer();
		renderer.setDataSeries(series);
		renderer.updateScores();
		assert.deepEqual(renderer.results, expected());
		// A forming-candle replacement carries the warmed snapshot through DataSeries.addBar.
		const update = store.applyMessage(delta(count + alignment - 1, 33));
		assert.equal(update.kind, 'update');
		for (const b of update.bars) series.addBar(b);
		renderer.updateScores();
		assert.deepEqual(renderer.results, expected());
		const before = store.bars.at(-1).rollingCvd;
		store.applyMessage(delta(count + alignment - 1, 33));
		assert.deepEqual(store.bars.at(-1).rollingCvd, before);
		for (let i = 0; i < 5; i++) {
			store.applyMessage(candle(count + alignment + i, 100));
			store.applyMessage(delta(count + alignment + i, 1));
		}
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
		assert.ok(store.bars.every((b) => b.rollingCvd.sampleCount === 2016));
		store.setTimeframe('1m');
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
		store.setTimeframe('5m');
		assert.deepEqual(
			store.bars.map((b) => b.rollingCvd),
			expected()
		);
	}
});

test('price-only hidden history cannot count as observed CVD warmup', () => {
	const store = new MarketDataStore();
	const rows = Array.from({ length: 21 * 24 * 60 + 5 }, (_, i) => row(i));
	for (const r of rows.slice(0, 7 * 24 * 60 + 5)) r.trade_delta = null;
	store.applyHistory(rows);
	const first = store.bars[0].rollingCvd;
	assert.equal(first.windowCount, 2016);
	assert.equal(first.sampleCount, 1);
	assert.equal(first.partial, true);
	assert.equal(first.score, 0);
	assert.equal(store.bars[2015].rollingCvd.sampleCount, 2016);
	assert.equal(store.bars[2015].rollingCvd.partial, false);
});
