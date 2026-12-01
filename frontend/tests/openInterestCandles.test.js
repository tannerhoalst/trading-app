import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles } from '../../packages/market-features/timeframes.js';
import { historicalRowToBar } from '../../packages/market-features/protocol.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { openInterestCandle } from '../src/lib/indicators/openInterest.js';
import { OpenInterestRenderer } from '../src/lib/chart/renderers/OpenInterestRenderer.js';

const bar = (time, ohlc) => ({
	time,
	open: 10,
	high: 11,
	low: 9,
	close: 10,
	openInterest: ohlc.close,
	openInterestOhlc: { ...ohlc, coverage_complete: true }
});

test('OI OHLC survives history, chart storage, live corrections and larger timeframes', () => {
	const first = { coverage_complete: true, open: 100, high: 140, low: 90, close: 110 };
	const history = historicalRowToBar({
		candle_open_time: 0,
		candle: { open: 10, high: 11, low: 9, close: 10 },
		open_interest: 110,
		open_interest_ohlc: { ...first, venue_mask: 47 }
	});
	assert.deepEqual(history.openInterestOhlc, { ...first, venue_mask: 47 });
	const data = new DataSeries();
	data.loadBars([history, bar(60000, { open: 110, high: 130, low: 80, close: 95 })]);
	let aggregate = aggregateCandles(data.bars, '5m')[0];
	assert.deepEqual(aggregate.openInterestOhlc, {
		coverage_complete: true,
		open: 100,
		high: 140,
		low: 80,
		close: 95
	});
	data.addBar(bar(60000, { open: 110, high: 150, low: 70, close: 120 }));
	aggregate = aggregateCandles(data.bars, '5m')[0];
	assert.deepEqual(aggregate.openInterestOhlc, {
		coverage_complete: true,
		open: 100,
		high: 150,
		low: 70,
		close: 120
	});
	assert.equal(aggregate.openInterest, 120);
	assert.deepEqual(
		aggregateCandles([{ ...history, openInterestOhlc: null }], '5m')[0].openInterestOhlc,
		null
	);
});

test('unverified old candles and missing minutes cannot create extrema in larger OI candles', () => {
	const verified = bar(0, { open: 200000, high: 200010, low: 200000, close: 200010 });
	const legacy = {
		...bar(60000, { open: 200010, high: 200010, low: 150000, close: 200010 }),
		openInterestOhlc: { open: 200010, high: 200010, low: 150000, close: 200010 }
	};
	assert.equal(openInterestCandle(legacy), null);
	assert.equal(openInterestCandle({ openInterest: 150000 }), null);
	const result = aggregateCandles(
		[verified, legacy, { time: 120000, openInterest: 150000 }],
		'5m'
	)[0];
	assert.equal(result.openInterestOhlc.low, 200000);
	assert.equal(result.openInterest, null);
	assert.equal(result.openInterestOhlc.coverage_complete, false);
	const data = new DataSeries();
	data.loadBars(
		[verified, bar(120000, { open: 200010, high: 200020, low: 200010, close: 200020 })],
		true
	);
	assert.equal(data.bars[1].openInterest, null);
	assert.equal(data.bars[1].openInterestOhlc, null);
	const historical = historicalRowToBar({
		candle_open_time: 60000,
		candle: { open: 1, high: 1, low: 1, close: 1 },
		open_interest: 200010,
		open_interest_ohlc: legacy.openInterestOhlc
	});
	assert.equal(historical.openInterest, null);
	assert.equal(historical.openInterestOhlc, null);
});

test('raw OI trace scales independently, breaks at unavailable closes, and sits between shading and change candles', () => {
	const bars = [4, -2, 0, null, 8, 4].map((delta, i) =>
		delta === null
			? { time: i * 60000 }
			: bar(i * 60000, { open: 100, high: 110, low: 90, close: 100 + delta })
	);
	bars[4].openInterestOhlc.coverage_complete = false;
	bars[0].openInterestZScore = 2;
	const indicator = new OpenInterestRenderer();
	const visible = { data: bars, fromIndex: 0 };
	indicator.setDataSeries({ bars });
	indicator.setTimeScale({
		getBarTotalWidth: () => 20,
		getVisibleData: () => visible,
		indexToX: (i) => i * 20 + 10,
		getBarWidth: () => 16
	});
	indicator.updateRange();
	const bodies = [];
	const trace = [];
	const layers = [];
	let path;
	const ctx = {
		save() {},
		restore() {},
		beginPath() {
			path = [];
		},
		rect() {},
		clip() {},
		getTransform: () => ({ a: 2 }),
		createLinearGradient() {
			return { addColorStop() {} };
		},
		setLineDash() {},
		moveTo(x, y) {
			path.push(['move', x, y]);
		},
		lineTo(x, y) {
			path.push(['line', x, y]);
		},
		stroke() {
			if (this.strokeStyle === '#ffffff') {
				layers.push('trace');
				assert.equal(this.lineWidth, 0.5);
				trace.push(...path);
			}
		},
		fillRect(x, y, w, h) {
			if (typeof this.fillStyle === 'object') layers.push('shading');
			else {
				layers.push('candle');
				bodies.push([this.fillStyle, x, y, w, h]);
			}
		}
	};
	indicator.renderGuides(ctx, 0, 50, 200, 100);
	indicator.renderValues(ctx, 0, 50, 200, 100, visible);
	assert.deepEqual(layers, ['shading', 'trace', 'candle', 'candle', 'candle', 'candle']);
	assert.deepEqual(trace, [
		['move', 9.75, 91],
		['line', 10.25, 91],
		['line', 30, 145],
		['line', 50, 127],
		['move', 89.75, 55],
		['line', 90.25, 55],
		['line', 110, 91]
	]);
	assert.deepEqual(bodies, [
		['#00cc00', 2, 55, 16, 45],
		['#ff3333', 22, 100, 16, 22.5],
		['#999', 42, 99.75, 16, 0.5],
		['#00cc00', 102, 55, 16, 45]
	]);

	const fullTrace = trace.splice(0);
	layers.length = 0;
	indicator.showChanges = false;
	indicator.updateRange();
	indicator.renderGuides(ctx, 0, 50, 200, 100);
	indicator.renderValues(ctx, 0, 50, 200, 100, visible);
	assert.deepEqual(layers, ['shading', 'trace']);
	assert.deepEqual(trace, fullTrace);
});

test('OI axis keeps the last verified close through a gap without looking ahead', () => {
	const indicator = new OpenInterestRenderer();
	const previous = bar(60000, { open: 100, high: 110, low: 90, close: 104 });
	const next = bar(300000, { open: 110, high: 130, low: 100, close: 125 });
	const bars = [previous, { time: 120000 }, { time: 180000 }, next];
	const visible = { fromIndex: 1, data: bars.slice(1, 3) };
	indicator.setDataSeries({ bars });
	indicator.setTimeScale({ getVisibleData: () => visible });
	indicator.updateRange();
	assert.equal(indicator.latestVerified, previous);
	assert.equal(indicator.getCursorReadout(5, 50), null);

	visible.data.push(next);
	indicator.updateRange();
	assert.equal(indicator.latestVerified, next);
});
