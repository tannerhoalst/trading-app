import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles } from '../src/lib/utils/timeframeAggregator.js';
import {
	historicalRowToBar,
	mergeHistoricalAndLiveBars
} from '../src/lib/protocol/marketDataClient.js';
import { DataSeries } from '../src/lib/trading-charts/DataSeries.js';
import { OpenInterestIndicator } from '../src/lib/trading-charts/indicators/OpenInterestIndicator.js';
import { openInterestCandle } from '../src/lib/utils/openInterest.js';

const bar = (time, ohlc) => ({
	time,
	open: 10,
	high: 11,
	low: 9,
	close: 10,
	openInterest: ohlc.close,
	openInterestOhlc: ohlc
});

test('OI OHLC survives history, chart storage, live corrections and larger timeframes', () => {
	const first = { open: 100, high: 140, low: 90, close: 110 };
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
	assert.deepEqual(aggregate.openInterestOhlc, { open: 100, high: 140, low: 80, close: 95 });
	data.addBar(bar(60000, { open: 110, high: 150, low: 70, close: 120 }));
	aggregate = aggregateCandles(data.bars, '5m')[0];
	assert.deepEqual(aggregate.openInterestOhlc, { open: 100, high: 150, low: 70, close: 120 });
	assert.equal(aggregate.openInterest, 120);
	const merged = mergeHistoricalAndLiveBars(
		[history],
		[bar(0, { open: 100, high: 160, low: 90, close: 130 })],
		new Map()
	);
	assert.equal(merged[0].openInterestOhlc.high, 160);
	assert.deepEqual(
		aggregateCandles([{ ...history, openInterestOhlc: null }], '5m')[0].openInterestOhlc,
		{ open: 110, high: 110, low: 110, close: 110 }
	);
});

test('OI draws rising blue and falling red bodies with gray wicks scaled to extremes', () => {
	const indicator = new OpenInterestIndicator();
	const visible = {
		fromIndex: 2,
		data: [
			bar(0, { open: 100, high: 140, low: 90, close: 110 }),
			bar(60000, { open: 110, high: 120, low: 80, close: 95 })
		]
	};
	indicator.setTimeScale({
		getVisibleData: () => visible,
		indexToX: (index) => index * 20,
		getBarWidth: () => 10
	});
	indicator.updateRange();
	assert.equal(indicator.currentMin, 80);
	assert.equal(indicator.currentMax, 140);
	const wicks = [],
		bodies = [];
	const ctx = {
		save() {},
		restore() {},
		beginPath() {},
		rect() {},
		clip() {},
		moveTo() {},
		lineTo() {},
		stroke() {
			wicks.push(this.strokeStyle);
		},
		fillRect(x, y, width, height) {
			bodies.push({ x, y, width, height, color: this.fillStyle });
		}
	};
	indicator.renderValues(ctx, 0, 0, 100, 100, visible);
	assert.deepEqual(wicks, ['#9ca3af', '#9ca3af']);
	assert.deepEqual(
		bodies.map((body) => body.color),
		['#3b82f6', '#ef4444']
	);
	assert.ok(bodies.every((body) => body.height > 1));
	assert.equal(indicator.getCursorReadout(0, 100).value, 140);
	assert.equal(indicator.getCursorReadout(100, 100).value, 80);
	assert.equal(openInterestCandle({ openInterest: null }), null);
});
