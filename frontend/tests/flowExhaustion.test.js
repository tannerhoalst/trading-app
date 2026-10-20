import test from 'node:test';
import assert from 'node:assert/strict';
import { flowExhaustion } from '../src/lib/indicators/flowExhaustion.js';
import { tradeDeltaToBar } from '../src/lib/indicators/rollingCvd.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { renderFlowConfirmations } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';

const interval = 300_000;
const start = Date.UTC(2026, 9, 1);
function fixture(length = 1100) {
	return Array.from({ length }, (_, i) => {
		const price = 100 + 4 * Math.sin(i / 30);
		return {
			time: i * interval,
			open: price,
			high: price + 0.2,
			low: price - 0.2,
			close: price,
			volume: 100,
			perpVolume: 1000,
			spotVolume: 100,
			perpDelta: 500 * Math.sin(i / 30),
			spotDelta: 0
		};
	});
}

test('flow pressure uses matching market volume, warmup and trailing reference samples', () => {
	const bars = fixture();
	const results = flowExhaustion(bars);
	assert.equal(results[10].score, null);
	assert.equal(results[100].status, 'warming');
	assert.equal(results[200].status, 'ready');
	assert.ok(results.some((r) => r.score > 0));
	assert.ok(results.some((r) => r.score < 0));
	assert.ok(results.some((r) => r.score === 0));
	for (const i of [200, 900, 1099]) {
		const window = bars.slice(i - 11, i + 1);
		const expected = window.reduce((sum, b) => sum + b.perpDelta, 0) / 12000;
		assert.ok(Math.abs(results[i].perpPressure - expected) < 1e-12);
		const reference = results
			.slice(Math.max(0, i - 864), i)
			.map((r) => r.spread)
			.filter(Number.isFinite);
		const mean = reference.reduce((a, b) => a + b, 0) / reference.length;
		const sd = Math.max(
			0.03,
			Math.sqrt(reference.reduce((a, b) => a + (b - mean) ** 2, 0) / reference.length)
		);
		assert.ok(Math.abs(results[i].flowZ - (results[i].spread - mean) / sd) < 1e-10);
	}
	const scaled = flowExhaustion(
		bars.map((b) => ({ ...b, perpVolume: b.perpVolume * 50, perpDelta: b.perpDelta * 50 }))
	);
	for (let i = 0; i < results.length; i++) {
		assert.ok(Math.abs((results[i].score ?? 0) - (scaled[i].score ?? 0)) < 1e-10);
	}
});

test('steady selling in a downtrend stays neutral; price stretch alone cannot create a setup', () => {
	const bars = fixture().map((b, i) => ({
		...b,
		open: 100 - i * 0.01,
		close: 100 - i * 0.01,
		high: 100.1 - i * 0.01,
		low: 99.9 - i * 0.01,
		perpDelta: -200
	}));
	const ready = flowExhaustion(bars).filter((r) => r.status === 'ready');
	assert.ok(ready.length > 500);
	assert.ok(ready.every((r) => r.score === 0 && r.signal === null));
});

test('missing/invalid volumes and time gaps cannot become neutral observations or bridge signals', () => {
	const bars = fixture();
	bars[600].spotVolume = null;
	const results = flowExhaustion(bars);
	assert.ok(results.slice(600, 612).every((r) => r.score === null && r.signal === null));
	assert.equal(results[612].status, 'ready');
	bars.splice(700, 1);
	assert.equal(flowExhaustion(bars)[700].status, 'unavailable');
	assert.equal(
		tradeDeltaToBar({ perp: 10, spot: 1, perp_volume: 5, spot_volume: 2 }, 0).perpVolume,
		null
	);
	assert.equal(
		flowExhaustion(fixture().map((b) => ({ ...b, spotVolume: undefined }))).at(-1).score,
		null
	);
});

test('scores are causal and confirmations require a later price break plus flow recovery', () => {
	const bars = fixture();
	const before = flowExhaustion(bars);
	const index = before.findIndex((r, i) => i > 200 && r.score < 0);
	const setup = bars.slice(0, index + 1);
	const price = Math.max(...setup.slice(-3).map((b) => b.high)) + 1;
	const rebound = {
		...bars[index + 1],
		open: price,
		high: price + 0.2,
		low: price - 0.2,
		close: price,
		perpDelta: 1000
	};
	const after = flowExhaustion([...setup, rebound]);
	assert.deepEqual(after.slice(0, -1), before.slice(0, index + 1));
	assert.equal(after.at(-1).signal, 'buy');
	const noPriceBreak = flowExhaustion([...setup, { ...bars[index + 1], perpDelta: 1000 }]);
	assert.equal(noPriceBreak.at(-1).signal, null);
	assert.equal(flowExhaustion([...setup, { ...rebound, perpDelta: -1000 }]).at(-1).signal, null);
	assert.deepEqual(flowExhaustion([...setup, rebound]), after); // absolute live replacements

	const fills = [];
	const ctx = {
		beginPath() {},
		moveTo() {},
		lineTo() {},
		closePath() {},
		stroke() {},
		fill() {
			fills.push(this.fillStyle);
		}
	};
	const scale = { indexToX: (i) => i * 10 };
	const visible = { fromIndex: index, data: [setup.at(-1), rebound] };
	renderFlowConfirmations(ctx, after, scale, visible, 0, 80);
	assert.equal(fills.length, 0); // the recovery candle is still live
	renderFlowConfirmations(ctx, [...after, { signal: null }], scale, visible, 0, 80);
	assert.deepEqual(fills, ['#2596be']);
});

test('aggregation preserves both denominators and invalidates gaps instead of using partial totals', () => {
	const minutes = Array.from({ length: 5 }, (_, i) => ({
		...fixture(1)[0],
		time: i * 60_000,
		deltaEndTime: (i + 1) * 60_000
	}));
	const full = aggregateCandles(minutes, '5m')[0];
	assert.equal(full.perpVolume, 5000);
	assert.equal(full.spotVolume, 500);
	assert.equal(
		aggregateCandles(
			minutes.filter((_, i) => i !== 2),
			'5m'
		)[0].spotVolume,
		null
	);
	assert.equal(aggregateCandles(minutes.slice(1), '5m')[0].perpVolume, null);
	minutes[2].spotVolume = null;
	assert.equal(aggregateCandles(minutes, '5m')[0].spotVolume, null);
});

test('store history, live replacements, late corrections and timeframe switches preserve flow results', () => {
	const rows = fixture(1000).map((b, i) => ({
		candle_open_time: start + i * 60_000,
		candle: b,
		trade_delta: {
			perp: b.perpDelta,
			spot: b.spotDelta,
			perp_volume: b.perpVolume,
			spot_volume: b.spotVolume
		}
	}));
	const store = new MarketDataStore();
	store.applyHistory(rows);
	const verify = () => {
		const intervalMs = store.timeframe === '1m' ? 60_000 : interval;
		assert.deepEqual(
			store.bars.map((b) => b.flowExhaustion),
			flowExhaustion([...store.cvdHistory.values()], intervalMs)
		);
	};
	verify();
	const message = {
		type: 'cvd',
		time: start + 999 * 60_000,
		trade_delta: { perp: -200, spot: 20, perp_volume: 300, spot_volume: 200 }
	};
	store.applyMessage(message);
	verify();
	const previous = store.bars.at(-1).flowExhaustion;
	store.applyMessage(message);
	assert.deepEqual(store.bars.at(-1).flowExhaustion, previous);
	store.applyMessage({ ...message, time: start + 200 * 60_000 });
	verify();
	store.setTimeframe('1m');
	verify();
});
