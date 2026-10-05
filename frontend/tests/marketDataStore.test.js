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
