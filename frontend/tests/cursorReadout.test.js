import assert from 'node:assert/strict';
import test from 'node:test';

import { ScalingEngine } from '../src/lib/chart/core/ScalingEngine.js';
import { OpenInterestRenderer } from '../src/lib/chart/renderers/OpenInterestRenderer.js';
import {
	cvdRange,
	isCvdRising,
	SignedFlowIndicator
} from '../src/lib/chart/renderers/SignedFlowIndicator.js';

test('price scale converts a cursor Y coordinate back to the displayed BTC price', () => {
	const scale = new ScalingEngine({
		startTimeMs: 0,
		endTimeMs: 1,
		minPrice: 60_000,
		maxPrice: 70_000,
		width: 1000,
		height: 500,
		rightMargin: 80,
		priceMargin: 0.1
	});

	const price = 64_321.25;
	assert.ok(Math.abs(scale.yToPrice(scale.priceToY(price)) - price) < 1e-9);
});

test('open-interest cursor reads the same aggregate BTC scale as the white line', () => {
	const indicator = new OpenInterestRenderer();
	indicator.setDataSeries({});
	indicator.setTimeScale({
		getVisibleData: () => ({
			data: [100_000, 110_000].map((value) => ({
				openInterest: value,
				openInterestOhlc: {
					open: value - 3.725,
					high: value,
					low: value - 4,
					close: value,
					coverage_complete: true
				}
			})),
			fromIndex: 0
		}),
		indexToX: (index) => index
	});

	assert.equal(indicator.getCursorReadout(0, 100).text, '110,000');
	assert.equal(indicator.getCursorReadout(50, 100).text, '105,000');
	assert.equal(indicator.getCursorReadout(100, 100).text, '100,000');
	const lineY = indicator.valueToPaneY(102_500, 0, 100);
	assert.equal(indicator.getCursorReadout(lineY, 100).value, 102_500);
	indicator.setTimeScale({ getVisibleData: () => ({ data: [] }) });
	assert.equal(indicator.getCursorReadout(50, 100), null);
});

test('signed-flow axis remains centered around zero', () => {
	const range = cvdRange([100_000_000, 125_000_000, 90_000_000]);
	assert.deepEqual(range, { min: -125_000_000, max: 125_000_000 });

	const indicator = new SignedFlowIndicator({ field: 'tradeCount' });
	indicator.updateRange([90_000_000, 125_000_000]);
	const value = 110_000_000;
	const y = indicator.valueToPaneY(value, 0, 100);
	assert.ok(Math.abs(indicator.getCursorReadout(y, 100).value - value) < 1e-6);
});

test('CVD line direction follows the interval change, not the cumulative sign', () => {
	assert.equal(isCvdRising(124_800_000, 145_000_000), false);
	assert.equal(isCvdRising(150_000_000, 124_800_000), true);
	assert.equal(isCvdRising(-20_000_000, -10_000_000), false);
	assert.equal(isCvdRising(-5_000_000, -10_000_000), true);
});
