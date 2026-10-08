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

function bar(close, overrides = {}) {
	return {
		open: close,
		high: close,
		low: close,
		close,
		volume: 1,
		vwap: 100,
		innerUpperBand: 105,
		upperBand: 110,
		innerLowerBand: 95,
		lowerBand: 90,
		perpDelta: 1,
		spotDelta: 0,
		deltaComplete: true,
		...overrides
	};
}

const excursionBars = () =>
	[100, 112, 111, 104, 100, 88, 89, 96, 100, 108, 104, 100, 92, 96].map((price, i) =>
		bar(price, { perpDelta: i >= 11 ? -100 : 1 })
	);

test('first valid candle seeds both lines without claiming an excursion', () => {
	const result = detectIndependentAnchors([bar(100)]);
	for (const side of ['red', 'teal']) {
		assert.deepEqual(result[`${side}Anchor`], {
			side,
			index: 0,
			extremePrice: 100,
			confirmedIndex: 0,
			initial: true
		});
	}
});

test('outer-band excursions confirm independently on a later return inside the inner band', () => {
	const bars = excursionBars();
	assert.equal(detectIndependentAnchors(bars, 3).redAnchor.index, 0);
	const red = detectIndependentAnchors(bars, 4);
	assert.equal(red.redAnchor.index, 1);
	assert.equal(red.redAnchor.confirmedIndex, 3);
	assert.equal(red.redAnchor.trigger, 'outer-band');
	assert.equal(red.tealAnchor.index, 0);
	assert.equal(detectIndependentAnchors(bars, 7).tealAnchor.index, 0);
	const teal = detectIndependentAnchors(bars, 8);
	assert.equal(teal.redAnchor.index, 1);
	assert.equal(teal.tealAnchor.index, 5);
	assert.equal(teal.tealAnchor.confirmedIndex, 7);
});

test('inner-band extensions need matching strong complete CVD and can reset inside older records', () => {
	const result = detectIndependentAnchors(excursionBars());
	assert.deepEqual(
		result.redAnchors.map((a) => a.index),
		[0, 1, 9]
	);
	assert.deepEqual(
		result.tealAnchors.map((a) => a.index),
		[0, 5, 12]
	);
	assert.equal(result.redAnchor.trigger, 'inner-band-cvd');
	assert.equal(result.tealAnchor.trigger, 'inner-band-cvd');
	assert.equal(result.redAnchor.triggerCvdScore, 1);
	assert.equal(result.tealAnchor.triggerCvdScore, -1);
	assert.equal(result.redAnchor.extremePrice, 108); // Below the earlier 112 high.
	assert.equal(result.tealAnchor.extremePrice, 92); // Above the earlier 88 low.
});

test('weak, opposite, missing or incomplete CVD cannot qualify inner-band extensions', () => {
	for (const side of ['red', 'teal']) {
		const extension = side === 'red' ? 108 : 92;
		const oppositeDelta = side === 'red' ? -1 : 1;
		for (const fields of [
			{ perpDelta: oppositeDelta },
			{ perpDelta: 0 },
			{ perpDelta: null },
			{ deltaComplete: false }
		]) {
			const bars = [bar(100, fields), bar(extension, fields), bar(100, fields)];
			assert.equal(detectIndependentAnchors(bars)[`${side}Anchor`].index, 0);
		}
	}
});

test('CVD threshold is inclusive at half-scale and ignores the display gradient', () => {
	// Cumulative differences 0, 100, 0, 75 normalize the final score to +0.5.
	for (const [delta, expectedCount] of [
		[75, 2],
		[74, 1]
	]) {
		const bars = [
			bar(100, { perpDelta: 0 }),
			bar(100, { perpDelta: 100 }),
			bar(100, { perpDelta: -100 }),
			bar(108, { perpDelta: delta }),
			bar(104)
		];
		assert.equal(detectIndependentAnchors(bars).redAnchors.length, expectedCount);
	}
});

test('outer-band wicks qualify without CVD, but strong CVD alone cannot trigger', () => {
	const noCvd = { perpDelta: null, spotDelta: null, deltaComplete: false };
	const result = detectIndependentAnchors([
		bar(100, noCvd),
		bar(104, { ...noCvd, high: 112 }),
		bar(103, noCvd)
	]);
	assert.equal(result.redAnchor.index, 1);
	assert.equal(result.redAnchor.confirmedIndex, 2);
	assert.equal(result.redAnchor.triggerCvdScore, null);
	const inside = detectIndependentAnchors([100, 102, 101, 104, 100].map((p) => bar(p)));
	assert.equal(inside.redAnchors.length, 1);
	assert.equal(inside.tealAnchors.length, 1);
});

test('one excursion tracks its most recent extreme and produces one confirmed anchor', () => {
	const bars = [100, 112, 111, 114, 114, 108, 107, 104, 103].map((p) => bar(p));
	assert.equal(detectIndependentAnchors(bars, 7).redAnchor.index, 0);
	const result = detectIndependentAnchors(bars);
	assert.deepEqual(
		result.redAnchors.map((a) => a.index),
		[0, 4]
	);
	assert.equal(result.redAnchor.triggerIndex, 1);
	assert.equal(result.redAnchor.confirmedIndex, 7);
});

test('the initial seed becomes a genuine marker if its excursion later confirms', () => {
	const result = detectIndependentAnchors([bar(112), bar(104)]);
	assert.equal(result.redAnchors.length, 1);
	assert.equal(result.redAnchor.index, 0);
	assert.equal(result.redAnchor.initial, false);
	assert.equal(result.redAnchor.confirmedIndex, 1);
});

test('confirmed anchors retain their volume-weighted historical segments', () => {
	const signals = calculateIndependentVwapSignals(excursionBars());
	assert.equal(signals.redVwap[2], (112 + 111) / 2);
	assert.equal(signals.tealVwap[6], (88 + 89) / 2);
	assert.equal(signals.redVwap[9], 108);
	assert.equal(signals.tealVwap[12], 92);
	assert.equal(signals.tealVwap[13], (92 + 96) / 2);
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

test('invalid candles and unavailable bands cancel a pending excursion', () => {
	for (const fields of [
		{ volume: 0 },
		{ close: NaN },
		{ vwap: null },
		{ upperBand: 100 },
		{ innerUpperBand: 100 }
	]) {
		const result = calculateIndependentVwapSignals([
			bar(100),
			bar(112),
			bar(108, fields),
			bar(104)
		]);
		assert.equal(result.redAnchor.index, 0);
	}
	const result = calculateIndependentVwapSignals([
		bar(200, { volume: 0 }),
		bar(NaN),
		bar(100),
		bar(101, { volume: 0 })
	]);
	assert.equal(result.redAnchor.index, 2);
	assert.equal(result.redVwap[3], null);
});

test('a weekly reset cancels candidates without restarting established VWAPs', () => {
	const monday = Date.UTC(2026, 9, 5, 13, 30);
	for (const shift of [0, 60 * 60_000]) {
		const bars = [100, 112, 104, 112, 108, 104].map((p, i) =>
			bar(p, {
				time: monday + shift + (i - 4) * 60_000,
				bandTime: monday + shift + (i - 4) * 60_000
			})
		);
		const result = detectIndependentAnchors(bars, bars.length, { sessionAnchor: monday + shift });
		assert.deepEqual(
			result.redAnchors.map((a) => a.index),
			[0, 1]
		);
	}
});

test('aggregated candles use bandTime to identify a reset within the candle', () => {
	const monday = Date.UTC(2026, 9, 5, 13, 30);
	const bars = [
		bar(100, { time: monday - 90 * 60_000 }),
		bar(112, { time: monday - 60 * 60_000 }),
		bar(104, { time: monday - 30 * 60_000, bandTime: monday }),
		bar(103, { time: monday + 30 * 60_000 })
	];
	assert.equal(detectIndependentAnchors(bars).redAnchor.index, 0);
});

test('the live candle cannot confirm an excursion but still contributes to the active VWAP', () => {
	const bars = [bar(100), bar(112), bar(104)];
	const renderer = new IndependentAnchoredVwapRenderer();
	const before = renderer.calculate(bars);
	assert.equal(before.redAnchor.index, 0);
	assert.equal(before.redVwap[2], (100 + 112 + 104) / 3);
	const after = renderer.calculate([...bars, bar(103)]);
	assert.equal(after.redAnchor.index, 1);
	assert.equal(after.redAnchor.confirmedIndex, 2);
	assert.equal(after.redVwap[3], (112 + 104 + 103) / 3);
});

test('corrected CVD or band data invalidates cached anchor decisions', () => {
	const bars = [bar(100), bar(108, { deltaComplete: false }), bar(104), bar(103)];
	const renderer = new IndependentAnchoredVwapRenderer();
	assert.equal(renderer.calculate(bars, { revision: 1 }).redAnchor.index, 0);
	bars[1].deltaComplete = true;
	assert.equal(renderer.calculate(bars, { revision: 2 }).redAnchor.index, 1);
	bars[1].innerUpperBand = 109;
	assert.equal(renderer.calculate(bars, { revision: 3 }).redAnchor.index, 0);
});

test('later excursions preserve completed history before the new extreme', () => {
	const bars = excursionBars();
	const before = calculateIndependentVwapSignals(bars);
	const after = calculateIndependentVwapSignals([...bars, bar(115), bar(104)]);
	assert.deepEqual(after.redVwap.slice(0, bars.length), before.redVwap);
	assert.deepEqual(after.tealVwap.slice(0, bars.length), before.tealVwap);
	assert.equal(after.redVwap[14], 115);
});

test('empty and wholly invalid history do not produce anchors', () => {
	for (const bars of [[], [bar(NaN), bar(100, { volume: 0 })]]) {
		const result = calculateIndependentVwapSignals(bars);
		assert.equal(result.redAnchor, null);
		assert.equal(result.tealAnchor, null);
	}
});

test('colored lines break at each independent restart instead of connecting vertically', () => {
	const bars = excursionBars();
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
			side === 'red' ? [0, 1, 9] : [0, 5, 12]
		);
		assert.equal(moves.length, bars.length);
	}
});
