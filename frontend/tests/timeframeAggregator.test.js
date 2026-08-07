import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles, DEFAULT_TIMEFRAME } from '../src/lib/utils/timeframeAggregator.js';

test('dashboard defaults to five-minute candles', () => {
	assert.equal(DEFAULT_TIMEFRAME, '5m');
});

test('aggregation preserves unavailable metrics and uses the latest cumulative imbalance', () => {
	const priceOnly = aggregateCandles(
		[
			{ time: 0, open: 100, high: 101, low: 99, close: 100, volume: 1, tapeSpeed: null },
			{ time: 60_000, open: 100, high: 102, low: 100, close: 101, volume: 2, tapeSpeed: null }
		],
		'5m'
	)[0];
	assert.equal(priceOnly.tapeSpeed, null);
	assert.equal(priceOnly.perpImbalance, null);

	const live = aggregateCandles(
		[
			{
				time: 0,
				open: 100,
				high: 101,
				low: 99,
				close: 100,
				volume: 1,
				tapeSpeed: 10,
				perpImbalance: 200,
				relativePerpImbalance: 0.2
			},
			{
				time: 60_000,
				open: 100,
				high: 102,
				low: 100,
				close: 101,
				volume: 2,
				tapeSpeed: 12,
				perpImbalance: -50,
				relativePerpImbalance: -0.1
			}
		],
		'5m'
	)[0];
	assert.equal(live.tapeSpeed, 22);
	assert.equal(live.perpImbalance, -50);
	assert.equal(live.relativePerpImbalance, -0.1);
});

test('aggregation uses the closing premium observation', () => {
	const result = aggregateCandles(
		[
			{ time: 0, open: 100, high: 101, low: 99, close: 100, volume: 1, premium: -3.5 },
			{
				time: 60_000,
				open: 100,
				high: 102,
				low: 100,
				close: 101,
				volume: 2,
				premium: 2.25
			}
		],
		'5m'
	)[0];

	assert.equal(result.premium, 2.25);
});

test('aggregation retains the closing deviation sigma for baseline z-scores', () => {
	const result = aggregateCandles(
		[
			{ time: 0, open: 100, high: 101, low: 99, close: 100, volume: 1, bandStd: 2 },
			{
				time: 60_000,
				open: 100,
				high: 102,
				low: 100,
				close: 101,
				volume: 2,
				bandStd: 3
			}
		],
		'5m'
	)[0];

	assert.equal(result.bandStd, 3);
});
