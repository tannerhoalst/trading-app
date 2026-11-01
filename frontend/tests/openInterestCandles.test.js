import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { historicalRowToBar } from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { openInterestCandle } from '../src/lib/indicators/openInterest.js';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';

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
		open_interest_ohlc: first
	});
	assert.deepEqual(history.openInterestOhlc, first);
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
	const merged = mergeHistoricalAndLiveBars(
		[history],
		[bar(0, { open: 100, high: 160, low: 90, close: 130 })],
		new Map()
	);
	assert.equal(merged[0].openInterestOhlc.high, 160);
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
	assert.equal(result.openInterest, 200010);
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

test('OI line breaks at missing/unverified samples and remains one physical pixel on HiDPI', () => {
	const bars = [100, 110, null, 105, 103, 102, 108].map((value, i) =>
		value === null
			? { time: i * 60000, openInterest: null }
			: bar(i * 60000, { open: value, high: value + 100, low: value - 50, close: value })
	);
	bars[4].openInterestOhlc.coverage_complete = false;
	const indicator = new OpenInterestCvdRenderer();
	const visible = { data: bars, fromIndex: 0 };
	indicator.setDataSeries({ bars, revision: 1 });
	indicator.setTimeScale({
		getVisibleData: () => visible,
		indexToX: (i) => 10 + i * 20,
		getBarTotalWidth: () => 20
	});
	indicator.updateRange();
	assert.equal(indicator.currentMin, 100);
	assert.equal(indicator.currentMax, 110);
	const paths = [];
	let path = [];
	const ctx = {
		save() {},
		restore() {},
		rect() {},
		clip() {},
		setLineDash() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push([x, y]);
		},
		lineTo(x, y) {
			path.push([x, y]);
		},
		getTransform() {
			return { a: 2 };
		},
		fillRect() {
			assert.fail('No candle bodies or CVD observations in this fixture');
		},
		stroke() {
			assert.equal(this.strokeStyle, '#ffffff');
			assert.equal(this.lineWidth, 0.5);
			paths.push(path);
		}
	};
	indicator.renderValues(ctx, 0, 50, 200, 100, visible);
	assert.deepEqual(
		paths.map((points) => points.map(([x]) => x)),
		[
			[10, 30],
			[110, 130]
		]
	);
	assert.deepEqual(paths[0], [
		[10, 145],
		[30, 55]
	]);
});
