import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { historicalRowToBar } from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { openInterestCandle } from '../src/lib/indicators/openInterest.js';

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
