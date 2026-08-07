import assert from 'node:assert/strict';
import test from 'node:test';

import { ScalingEngine } from '../src/lib/trading-charts/ScalingEngine.js';
import { PerpImbalanceIndicator } from '../src/lib/trading-charts/indicators/PerpImbalanceIndicator.js';
import { PremiumIndicator } from '../src/lib/trading-charts/indicators/PremiumIndicator.js';
import { TapeSpeedIndicator } from '../src/lib/trading-charts/indicators/TapeSpeedIndicator.js';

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

test('tape-speed cursor uses the visible raw trade-count axis', () => {
	const indicator = new TapeSpeedIndicator();
	indicator.setDataSeries({});
	indicator.setTimeScale({
		getVisibleData: () => ({
			data: [{ tapeSpeed: 100 }, { tapeSpeed: 300 }],
			fromIndex: 0
		}),
		indexToX: (index) => index
	});

	assert.equal(indicator.getCursorReadout(0, 100).text, '300');
	assert.equal(indicator.getCursorReadout(50, 100).text, '200');
	assert.equal(indicator.getCursorReadout(100, 100).text, '100');
});

test('open-interest cursor inverts the visible line range', () => {
	const indicator = new PerpImbalanceIndicator();
	indicator.visibleOiRange = { min: 100_000, max: 110_000 };

	assert.equal(indicator.getCursorReadout(0, 100).text, '110,000');
	assert.equal(indicator.getCursorReadout(50, 100).text, '105,000');
	assert.equal(indicator.getCursorReadout(100, 100).text, '100,000');
});

test('premium cursor reports signed basis points on its zero-centered axis', () => {
	const indicator = new PremiumIndicator();
	indicator.setRange({ scale_bps: 8 });

	assert.equal(indicator.getCursorReadout(5, 100).text, '+8.0 bp');
	assert.equal(indicator.getCursorReadout(50, 100).text, '0.0 bp');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-8.0 bp');
});
