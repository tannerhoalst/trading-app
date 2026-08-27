import test from 'node:test';
import assert from 'node:assert/strict';
import { aggregateCandles, DEFAULT_TIMEFRAME } from '../src/lib/utils/timeframeAggregator.js';

test('dashboard defaults to five-minute candles', () => {
	assert.equal(DEFAULT_TIMEFRAME, '5m');
});

test('aggregation uses closing aggregate indicator observations', () => {
	const result = aggregateCandles(
		[
			{
				time: 0,
				open: 100,
				high: 101,
				low: 99,
				close: 100,
				volume: 1,
				openInterest: 10,
				perpCvd: 20,
				spotCvd: 60,
				premium: -3.5
			},
			{
				time: 60_000,
				open: 100,
				high: 102,
				low: 100,
				close: 101,
				volume: 2,
				openInterest: 12,
				perpCvd: -20,
				spotCvd: 40,
				premium: 2.25
			}
		],
		'5m'
	)[0];
	assert.deepEqual(
		{
			open: result.open,
			high: result.high,
			low: result.low,
			close: result.close,
			volume: result.volume
		},
		{ open: 100, high: 102, low: 99, close: 101, volume: 3 }
	);
	assert.equal(result.openInterest, 12);
	assert.equal(result.perpCvd, -20);
	assert.equal(result.spotCvd, 40);
	assert.equal(result.premium, 2.25);
	assert.equal('perpDelta' in result, false);
});

test('aggregation retains the closing deviation-band state', () => {
	const result = aggregateCandles(
		[
			{ time: 0, open: 100, high: 101, low: 99, close: 100, volume: 1, bandStd: 2 },
			{ time: 60_000, open: 100, high: 102, low: 100, close: 101, volume: 2, bandStd: 3 }
		],
		'5m'
	)[0];
	assert.equal(result.bandStd, 3);
});
