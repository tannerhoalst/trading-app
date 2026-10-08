import assert from 'node:assert/strict';
import test from 'node:test';
import { IndependentAnchoredVwapRenderer } from '../src/lib/chart/renderers/IndependentAnchoredVwap.js';

import {
	buildCumulativeColoredPrices,
	buildIndependentVwapSeries,
	calculateAnchoredVwap,
	calculateIndependentVwapSignals,
	detectIndependentAnchors,
	redPriceSource,
	tealPriceSource
} from '../src/lib/indicators/independentAnchoredVwap.js';

function bar(close, { high = close, low = close, volume = 1 } = {}) {
	return { open: close, high, low, close, volume };
}

const swingBars = () =>
	[100, 103, 102, 101, 98, 99, 100, 104, 102, 101, 97, 99, 100].map((p) => bar(p));

test('both colors initialize without a swing signal on the first valid closed candle', () => {
	const result = detectIndependentAnchors([bar(100, { high: 101, low: 99 })]);
	assert.deepEqual(result.redAnchor, {
		side: 'red',
		index: 0,
		recordPrice: 101,
		confirmedIndex: 0,
		initial: true
	});
	assert.deepEqual(result.tealAnchor, {
		side: 'teal',
		index: 0,
		recordPrice: 99,
		confirmedIndex: 0,
		initial: true
	});
});

test('record wicks confirm independently after exactly two subsequent closed candles', () => {
	const bars = swingBars();
	assert.equal(detectIndependentAnchors(bars, 3).redAnchor.index, 0);
	const red = detectIndependentAnchors(bars, 4);
	assert.equal(red.redAnchor.index, 1);
	assert.equal(red.redAnchor.confirmedIndex, 3);
	assert.equal(red.tealAnchor.index, 0);
	assert.equal(detectIndependentAnchors(bars, 6).tealAnchor.index, 0);
	const teal = detectIndependentAnchors(bars, 7);
	assert.equal(teal.redAnchor.index, 1);
	assert.equal(teal.tealAnchor.index, 4);
	assert.equal(teal.tealAnchor.confirmedIndex, 6);
});

test('wicks trigger even when closes never set a record', () => {
	const bars = [bar(100), bar(100, { high: 110, low: 90 }), bar(100), bar(100)];
	const result = detectIndependentAnchors(bars);
	assert.equal(result.redAnchor.index, 1);
	assert.equal(result.tealAnchor.index, 1);
	assert.equal(result.highestHigh, 110);
	assert.equal(result.lowestLow, 90);
});

test('a more extreme wick replaces the pending candidate before confirmation', () => {
	for (const [side, prices] of [
		['red', [100, 110, 111, 109, 108]],
		['teal', [100, 90, 89, 91, 92]]
	]) {
		const bars = prices.map((p) => bar(p));
		assert.equal(detectIndependentAnchors(bars, 4)[`${side}Anchor`].index, 0);
		assert.equal(detectIndependentAnchors(bars)[`${side}Anchor`].index, 2);
	}
});

test('equal extremes cancel pending swings, and smaller swings never restart the line', () => {
	for (const [side, prices] of [
		['red', [100, 110, 110, 105, 109, 106, 105]],
		['teal', [100, 90, 90, 95, 91, 94, 95]]
	]) {
		const result = detectIndependentAnchors(prices.map((p) => bar(p)));
		assert.equal(result[`${side}Anchor`].index, 0);
	}
	const result = detectIndependentAnchors([100, 110, 105, 104, 109, 106, 105].map((p) => bar(p)));
	assert.deepEqual(
		result.redAnchors.map((a) => a.index),
		[0, 1]
	);
});

test('confirmed anchors retain historical segments while the latest anchors continue', () => {
	const signals = calculateIndependentVwapSignals(swingBars());
	assert.deepEqual(
		signals.redAnchors.map((anchor) => anchor.index),
		[0, 1, 7]
	);
	assert.deepEqual(
		signals.tealAnchors.map((anchor) => anchor.index),
		[0, 4, 10]
	);
	assert.equal(signals.redVwap[2], (103 + 102) / 2);
	assert.equal(signals.tealVwap[5], (98 + 99) / 2);
	assert.equal(signals.redVwap[7], 104);
	assert.equal(signals.tealVwap[10], 97);
	assert.equal(signals.redVwap[12], (104 + 102 + 101 + 97 + 99 + 100) / 6);
	assert.equal(signals.tealVwap[12], (97 + 99 + 100) / 3);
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

test('invalid candles cannot seed or confirm swings and break the visible line', () => {
	const bars = [
		bar(200, { volume: 0 }),
		bar(NaN),
		bar(100),
		bar(110),
		bar(105, { volume: 0 }),
		bar(104),
		bar(103)
	];
	const result = calculateIndependentVwapSignals(bars);
	assert.equal(result.redAnchor.index, 2);
	assert.equal(result.tealAnchor.index, 2);
	assert.equal(result.highestHigh, 110);
	assert.equal(result.lowestLow, 100);
	assert.equal(result.redVwap[4], null);
	assert.equal(result.tealVwap[4], null);
});

test('record selection is independent of VWAP and deviation-band fields', () => {
	const bars = swingBars();
	const enriched = bars.map((item) => ({
		...item,
		vwap: NaN,
		innerUpperBand: NaN,
		innerLowerBand: NaN
	}));
	assert.deepEqual(detectIndependentAnchors(enriched), detectIndependentAnchors(bars));
});

test('the live candle cannot confirm a swing but still contributes to its active VWAP', () => {
	const bars = [bar(100), bar(110), bar(105), bar(104)];
	const renderer = new IndependentAnchoredVwapRenderer();
	const before = renderer.calculate(bars);
	assert.equal(before.redAnchor.index, 0);
	assert.equal(before.redVwap[3], (100 + 110 + 105 + 104) / 4);
	const after = renderer.calculate([...bars, bar(103)]);
	assert.equal(after.redAnchor.index, 1);
	assert.equal(after.redAnchor.confirmedIndex, 3);
	assert.equal(after.redVwap[4], (110 + 105 + 104 + 103) / 4);
});

test('later confirmed anchors preserve completed history before the new extreme', () => {
	const bars = swingBars();
	const before = calculateIndependentVwapSignals(bars);
	const after = calculateIndependentVwapSignals([...bars, bar(115), bar(102), bar(101)]);
	assert.deepEqual(after.redVwap.slice(0, bars.length), before.redVwap);
	assert.deepEqual(after.tealVwap.slice(0, bars.length), before.tealVwap);
	assert.equal(after.redVwap[13], 115);
});

test('empty and wholly invalid history do not produce anchors', () => {
	for (const bars of [[], [bar(NaN), bar(100, { volume: 0 })]]) {
		const result = calculateIndependentVwapSignals(bars);
		assert.equal(result.redAnchor, null);
		assert.equal(result.tealAnchor, null);
	}
});

test('colored lines break at each independent restart instead of connecting vertically', () => {
	const bars = swingBars();
	const signals = calculateIndependentVwapSignals(bars);
	const renderer = new IndependentAnchoredVwapRenderer();
	for (const side of ['red', 'teal']) {
		const moves = [];
		const ctx = {
			beginPath() {},
			stroke() {},
			moveTo(x) {
				moves.push(['move', x]);
			},
			lineTo(x) {
				moves.push(['line', x]);
			}
		};
		renderer.renderSeries(
			ctx,
			signals[`${side}Vwap`],
			0,
			bars.length - 1,
			{ indexToX: (i) => i },
			{ priceToY: (value) => value },
			{ y: 0 },
			'#fff',
			signals[`${side}Anchors`]
		);
		assert.deepEqual(
			moves.filter(([command]) => command === 'move').map(([, x]) => x),
			side === 'red' ? [0, 1, 7] : [0, 4, 10]
		);
		assert.equal(moves.length, bars.length);
	}
});
