import assert from 'node:assert/strict';
import test from 'node:test';

import {
	buildCumulativeColoredPrices,
	buildIndependentVwapSeries,
	calculateAnchoredVwap,
	calculateIndependentVwapSignals,
	detectIndependentAnchors,
	redPriceSource,
	tealPriceSource
} from '../src/lib/trading-charts/IndependentAnchoredVwap.js';

function bar(close, { high = close, low = close, volume = 1 } = {}) {
	return { open: close, high, low, close, volume };
}

test('both colors initialize on the first valid closed candle', () => {
	const result = detectIndependentAnchors([bar(100)]);

	assert.deepEqual(result.redAnchor, { side: 'red', index: 0, recordClose: 100 });
	assert.deepEqual(result.tealAnchor, { side: 'teal', index: 0, recordClose: 100 });
	assert.equal(result.highestClose, 100);
	assert.equal(result.lowestClose, 100);
});

test('a new record-high close replaces only the red anchor', () => {
	const result = detectIndependentAnchors([bar(100), bar(102), bar(101), bar(103)]);

	assert.deepEqual(result.redAnchor, { side: 'red', index: 3, recordClose: 103 });
	assert.deepEqual(result.tealAnchor, { side: 'teal', index: 0, recordClose: 100 });
});

test('a new record-low close replaces only the teal anchor', () => {
	const result = detectIndependentAnchors([bar(100), bar(98), bar(99), bar(97)]);

	assert.deepEqual(result.redAnchor, { side: 'red', index: 0, recordClose: 100 });
	assert.deepEqual(result.tealAnchor, { side: 'teal', index: 3, recordClose: 97 });
});

test('red and teal records update independently throughout the session', () => {
	const prices = [100, 103, 98, 102, 97, 104, 99];
	const result = detectIndependentAnchors(prices.map((price) => bar(price)));

	assert.deepEqual(result.redAnchor, { side: 'red', index: 5, recordClose: 104 });
	assert.deepEqual(result.tealAnchor, { side: 'teal', index: 4, recordClose: 97 });
	assert.equal(result.highestClose, 104);
	assert.equal(result.lowestClose, 97);
});

test('local extremes and equal closes do not replace session records', () => {
	const result = detectIndependentAnchors(
		[100, 110, 105, 109, 110, 90, 95, 91, 90].map((price) => bar(price))
	);

	assert.equal(result.redAnchor.index, 1);
	assert.equal(result.tealAnchor.index, 5);
});

test('only the latest record anchor of each color is plotted', () => {
	const bars = [100, 103, 98, 104, 97, 101].map((price) => bar(price));
	const signals = calculateIndependentVwapSignals(bars);

	assert.equal(signals.redAnchors.length, 1);
	assert.equal(signals.tealAnchors.length, 1);
	assert.equal(signals.redAnchors[0].index, 3);
	assert.equal(signals.tealAnchors[0].index, 4);
	assert.equal(signals.redVwap[2], null);
	assert.equal(signals.tealVwap[3], null);
	assert.equal(signals.redVwap[3], 104);
	assert.equal(signals.tealVwap[4], 97);
	assert.ok(Number.isFinite(signals.redVwap[5]));
	assert.ok(Number.isFinite(signals.tealVwap[5]));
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

test('series construction preserves the asymmetric high and low formulas', () => {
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

test('barCount excludes an unclosed record from both anchors', () => {
	const bars = [bar(100, { high: 101, low: 99 }), bar(110, { high: 111, low: 90 })];
	const closedOnly = detectIndependentAnchors(bars, 1);
	const signals = calculateIndependentVwapSignals(bars, 1);

	assert.equal(closedOnly.redAnchor.index, 0);
	assert.equal(closedOnly.tealAnchor.index, 0);
	assert.equal(signals.redAnchor.index, 0);
	assert.equal(signals.tealAnchor.index, 0);
	assert.equal(signals.redVwap[1], (101 + 111) / 2);
	assert.equal(signals.tealVwap[1], (99 + 90) / 2);
});

test('invalid candles are skipped and the first valid candle initializes both colors', () => {
	const result = detectIndependentAnchors([
		bar(200, { volume: 0 }),
		bar(Number.NaN),
		bar(100),
		bar(110, { volume: 0 }),
		bar(90)
	]);

	assert.equal(result.redAnchor.index, 2);
	assert.equal(result.tealAnchor.index, 4);
	assert.equal(result.highestClose, 100);
	assert.equal(result.lowestClose, 90);
});

test('record selection is independent of VWAP and deviation-band fields', () => {
	const bars = [bar(100), bar(105), bar(95)].map((item) => ({
		...item,
		vwap: Number.NaN,
		innerUpperBand: Number.NaN,
		innerLowerBand: Number.NaN
	}));
	const result = detectIndependentAnchors(bars);

	assert.equal(result.redAnchor.index, 1);
	assert.equal(result.tealAnchor.index, 2);
});
