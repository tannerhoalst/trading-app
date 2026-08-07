import assert from 'node:assert/strict';
import test from 'node:test';

import {
	buildCumulativeColoredPrices,
	buildIndependentVwapSeries,
	calculateAnchoredVwap,
	calculateCenterVwapDistancePct,
	calculateIndependentVwapSignals,
	detectIndependentAnchors,
	redPriceSource,
	tealPriceSource
} from '../src/lib/trading-charts/IndependentAnchoredVwap.js';

function bar(price, { volume = 1, baselineVwap = 100 } = {}) {
	return {
		open: price,
		high: price,
		low: price,
		close: price,
		volume,
		vwap: baselineVwap
	};
}

test('the first outside bar creates a candidate but not a colored anchor', () => {
	const result = detectIndependentAnchors([bar(104)]);

	assert.equal(result.redAnchor, null);
	assert.equal(result.tealAnchor, null);
	assert.deepEqual(result.redCandidate, { side: 'red', index: 0, distancePct: 4 });
	assert.equal(result.tealCandidate, null);
});

test('default percentage gates confirm ordinary sub-one-percent BTC excursions', () => {
	const red = detectIndependentAnchors([bar(100), bar(100.3), bar(100.4), bar(100.2)]);
	const teal = detectIndependentAnchors([bar(100), bar(99.7), bar(99.6), bar(99.8)]);

	assert.equal(red.redAnchor.index, 2);
	assert.equal(red.tealAnchor, null);
	assert.equal(teal.tealAnchor.index, 2);
	assert.equal(teal.redAnchor, null);
});

test('positive reentry confirms the furthest positive percentage close', () => {
	const result = detectIndependentAnchors([bar(100), bar(103), bar(104), bar(100.1)]);

	assert.deepEqual(result.redAnchor, {
		side: 'red',
		index: 2,
		confirmationIndex: 3,
		distancePct: 4
	});
	assert.equal(result.tealAnchor, null);
	assert.equal(result.redCandidate, null);
});

test('negative reentry confirms the furthest negative percentage close', () => {
	const result = detectIndependentAnchors([bar(100), bar(97), bar(96), bar(99.9)]);

	assert.deepEqual(result.tealAnchor, {
		side: 'teal',
		index: 2,
		confirmationIndex: 3,
		distancePct: -4
	});
	assert.equal(result.redAnchor, null);
	assert.equal(result.tealCandidate, null);
});

test('a new red confirmation replaces red without resetting teal', () => {
	const prices = [100, 103, 104, 100, 97, 96, 100, 105, 100];
	const result = detectIndependentAnchors(prices.map((price) => bar(price)));

	assert.deepEqual(
		result.confirmations.map(({ side, index }) => ({ side, index })),
		[
			{ side: 'red', index: 2 },
			{ side: 'teal', index: 5 },
			{ side: 'red', index: 7 }
		]
	);
	assert.equal(result.redAnchor.index, 7);
	assert.equal(result.tealAnchor.index, 5);
});

test('a new teal confirmation replaces teal without resetting red', () => {
	const prices = [100, 103, 104, 100, 97, 96, 100, 105, 100, 95, 100];
	const result = detectIndependentAnchors(prices.map((price) => bar(price)));

	assert.deepEqual(
		result.confirmations.map(({ side, index }) => ({ side, index })),
		[
			{ side: 'red', index: 2 },
			{ side: 'teal', index: 5 },
			{ side: 'red', index: 7 },
			{ side: 'teal', index: 9 }
		]
	);
	assert.equal(result.redAnchor.index, 7);
	assert.equal(result.tealAnchor.index, 9);
});

test('red and teal candidates are tracked independently from existing anchors', () => {
	const prices = [100, 103, 104, 100, 97, 96, 100, 105, 100, 95];
	const result = detectIndependentAnchors(prices.map((price) => bar(price)));

	assert.equal(result.redAnchor.index, 7);
	assert.equal(result.tealAnchor.index, 5);
	assert.equal(result.redCandidate, null);
	assert.deepEqual(result.tealCandidate, { side: 'teal', index: 9, distancePct: -5 });
});

test('only the latest anchor of each color is plotted and both active series overlap', () => {
	const prices = [100, 103, 104, 100, 97, 96, 100, 105, 100, 95, 100];
	const bars = prices.map((price) => bar(price));
	const signals = calculateIndependentVwapSignals(bars);

	assert.equal(signals.redAnchors.length, 1);
	assert.equal(signals.tealAnchors.length, 1);
	assert.equal(signals.redAnchors[0].index, 7);
	assert.equal(signals.tealAnchors[0].index, 9);
	assert.equal(signals.redVwap[2], null);
	assert.equal(signals.tealVwap[5], null);
	assert.equal(signals.redVwap[7], 105);
	assert.equal(signals.tealVwap[9], 95);
	assert.ok(Number.isFinite(signals.redVwap[9]));
	assert.ok(Number.isFinite(signals.tealVwap[9]));
	assert.ok(Number.isFinite(signals.redVwap[10]));
	assert.ok(Number.isFinite(signals.tealVwap[10]));
});

test('percentage distance is measured from the unchanged center VWAP', () => {
	assert.equal(calculateCenterVwapDistancePct(103, 100), 3);
	assert.equal(calculateCenterVwapDistancePct(96, 100), -4);
	assert.equal(calculateCenterVwapDistancePct(100, 0), null);
});

test('red and teal price sources and anchored VWAPs match manual calculations', () => {
	const bars = [
		{ high: 12, low: 8, close: 10, volume: 1 },
		{ high: 24, low: 16, close: 20, volume: 3 }
	];
	const cumulative = buildCumulativeColoredPrices(bars);

	assert.equal(redPriceSource(bars[0]), 12);
	assert.equal(tealPriceSource(bars[0]), 8);
	assert.equal(calculateAnchoredVwap(cumulative, 'red', 0, 1), (12 * 1 + 24 * 3) / 4);
	assert.equal(calculateAnchoredVwap(cumulative, 'teal', 0, 1), (8 * 1 + 16 * 3) / 4);
});

test('series construction applies each asymmetric volume-weighted formula', () => {
	const bars = [
		{ high: 12, low: 8, close: 10, volume: 1 },
		{ high: 24, low: 16, close: 20, volume: 3 },
		{ high: 36, low: 24, close: 30, volume: 2 }
	];
	const series = buildIndependentVwapSeries(bars, {
		redAnchor: { side: 'red', index: 0 },
		tealAnchor: { side: 'teal', index: 1 }
	});

	assert.equal(series.redVwap[1], (12 * 1 + 24 * 3) / 4);
	assert.equal(series.redVwap[2], (12 * 1 + 24 * 3 + 36 * 2) / 6);
	assert.equal(series.tealVwap[1], 16);
	assert.equal(series.tealVwap[2], (16 * 3 + 24 * 2) / 5);
});

test('barCount excludes an unclosed threshold crossing from both candidate tracks', () => {
	const bars = [bar(100), bar(103)];
	const closedOnly = detectIndependentAnchors(bars, {}, 1);

	assert.equal(closedOnly.redAnchor, null);
	assert.equal(closedOnly.tealAnchor, null);
	assert.equal(closedOnly.redCandidate, null);
	assert.equal(closedOnly.tealCandidate, null);
	assert.equal(closedOnly.distancePct.length, 1);
});

test('zero-volume candles and invalid center VWAP values cannot create anchors', () => {
	const zeroVolume = detectIndependentAnchors([bar(104, { volume: 0 }), bar(100, { volume: 1 })]);
	assert.equal(zeroVolume.confirmations.length, 0);
	assert.equal(zeroVolume.redCandidate, null);
	assert.equal(zeroVolume.tealCandidate, null);

	const zeroCenter = detectIndependentAnchors([
		bar(104, { baselineVwap: 0 }),
		bar(100, { baselineVwap: 0 })
	]);
	assert.equal(zeroCenter.confirmations.length, 0);
	assert.equal(zeroCenter.redCandidate, null);
	assert.equal(zeroCenter.tealCandidate, null);
});

test('positive and negative thresholds are independently configurable', () => {
	const red = detectIndependentAnchors([bar(100), bar(101.6), bar(101.4)], {
		positiveDistancePct: 1.5,
		negativeDistancePct: -2.5
	});
	const teal = detectIndependentAnchors([bar(100), bar(98.4), bar(98.6)], {
		positiveDistancePct: 2.5,
		negativeDistancePct: -1.5
	});

	assert.equal(red.redAnchor.index, 1);
	assert.equal(red.tealAnchor, null);
	assert.equal(teal.tealAnchor.index, 1);
	assert.equal(teal.redAnchor, null);
});
