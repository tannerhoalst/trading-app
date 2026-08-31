import assert from 'node:assert/strict';
import test from 'node:test';

import { ScalingEngine } from '../src/lib/trading-charts/ScalingEngine.js';
import { OpenInterestIndicator } from '../src/lib/trading-charts/indicators/OpenInterestIndicator.js';
import {
	PremiumIndicator,
	premiumPercentRange
} from '../src/lib/trading-charts/indicators/PremiumIndicator.js';
import {
	cvdRange,
	isCvdRising,
	PerpCvdIndicator,
	SpotCvdIndicator
} from '../src/lib/trading-charts/indicators/SignedFlowIndicator.js';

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

test('open-interest cursor uses the visible raw BTC axis', () => {
	const indicator = new OpenInterestIndicator();
	indicator.setDataSeries({});
	indicator.setTimeScale({
		getVisibleData: () => ({
			data: [{ openInterest: 100_000 }, { openInterest: 110_000 }],
			fromIndex: 0
		}),
		indexToX: (index) => index
	});

	assert.equal(indicator.getCursorReadout(0, 100).text, '110,000');
	assert.equal(indicator.getCursorReadout(50, 100).text, '105,000');
	assert.equal(indicator.getCursorReadout(100, 100).text, '100,000');
});

test('CVD panes bind independently to perpetual and spot cumulative deltas', () => {
	const perpetual = new PerpCvdIndicator();
	const spot = new SpotCvdIndicator();

	assert.equal(perpetual.field, 'perpCvd');
	assert.equal(perpetual.name, 'Aggregate Perpetual CVD (weekly cumulative)');
	assert.equal(spot.field, 'spotCvd');
	assert.equal(spot.name, 'Aggregate Spot CVD (weekly cumulative)');
});

test('CVD keeps cumulative bars centered around zero', () => {
	const range = cvdRange([100_000_000, 125_000_000, 90_000_000]);
	assert.deepEqual(range, { min: -125_000_000, max: 125_000_000 });

	const indicator = new PerpCvdIndicator();
	indicator.updateRange([90_000_000, 125_000_000]);
	const value = 110_000_000;
	const y = indicator.valueToPaneY(value, 0, 100);
	assert.ok(Math.abs(indicator.getCursorReadout(y, 100).value - value) < 1e-6);
});

test('CVD color direction follows the interval change, not the cumulative sign', () => {
	assert.equal(isCvdRising(124_800_000, 145_000_000), false);
	assert.equal(isCvdRising(150_000_000, 124_800_000), true);
	assert.equal(isCvdRising(-20_000_000, -10_000_000), false);
	assert.equal(isCvdRising(-5_000_000, -10_000_000), true);
});

test('premium percentage scale is asymmetric around zero when visible extremes are asymmetric', () => {
	assert.deepEqual(premiumPercentRange([-25, 100]), { min: -0.25, max: 1 });

	const indicator = new PremiumIndicator();
	indicator.updateRange([-25, 100]);
	const zeroY = indicator.percentToPaneY(0, 0, 100);

	assert.ok(indicator.percentToPaneY(1, 0, 100) < zeroY);
	assert.ok(indicator.percentToPaneY(-0.25, 0, 100) > zeroY);
	assert.equal(indicator.getCursorReadout(5, 100).text, '+1.00%');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-0.250%');
	assert.ok(Math.abs(indicator.getCursorReadout(zeroY, 100).value) < 1e-12);
	assert.equal(indicator.colorForValue(-0.1), '#22c55e');
	assert.equal(indicator.colorForValue(0.1), '#ef4444');
});
