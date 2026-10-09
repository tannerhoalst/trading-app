import assert from 'node:assert/strict';
import test from 'node:test';
import { IndependentAnchoredVwapRenderer } from '../src/lib/chart/renderers/IndependentAnchoredVwap.js';
import { CVD_WINDOW_BARS, rollingCvd } from '../src/lib/indicators/rollingCvd.js';
import {
	buildCumulativeColoredPrices,
	buildIndependentVwapSeries,
	calculateAnchoredVwap,
	calculateIndependentVwapSignals,
	detectIndependentAnchors,
	redPriceSource,
	tealPriceSource
} from '../src/lib/indicators/independentAnchoredVwap.js';

function flow(values) {
	return values.map((value, index) => ({
		time: index * 60_000,
		open: 100 + index,
		high: 101 + index,
		low: 99 + index,
		close: 100 + index,
		volume: 1,
		perpDelta: value - (values[index - 1] ?? 0),
		spotDelta: 0,
		deltaComplete: true
	}));
}
const records = () => flow([0, 10, 11, 11, 8, 9, 11, 12, 13, 0, -5, -6, -6, -4, -7]);
const indices = (result, side) => result[`${side}Anchors`].map((anchor) => anchor.index);

test('one observed candle seeds both lines without claiming a CVD record', () => {
	for (const side of ['red', 'teal']) {
		const anchor = detectIndependentAnchors(flow([50]))[`${side}Anchor`];
		assert.equal(anchor.initial, true);
		assert.equal(anchor.index, 0);
	}
	assert.equal(calculateIndependentVwapSignals(flow([50]), 0).livePreviews.length, 0);
});

test('first strict record starts each run, ties do not rearm, and pullbacks allow fresh records', () => {
	const result = detectIndependentAnchors(records());
	assert.deepEqual(indices(result, 'red'), [0, 1, 7]);
	assert.deepEqual(indices(result, 'teal'), [0, 10, 14]);
	assert.equal(result.redAnchor.trigger, 'cvd-new-high');
	assert.equal(result.tealAnchor.trigger, 'cvd-new-low');
	assert.equal(result.redAnchor.triggerCvdDifference, 12);
	assert.equal(result.redAnchor.previousCvdExtreme, 11);
	assert.equal(result.redAnchor.confirmedIndex, 7);
	assert.equal(result.redAnchor.extremePrice, 108);
	assert.equal(result.tealAnchor.extremePrice, 113);
});

test('a plateau at an extreme cannot restart the line when the run continues', () => {
	assert.deepEqual(indices(detectIndependentAnchors(flow([0, 10, 10, 11, 11, 12])), 'red'), [0, 1]);
	assert.deepEqual(
		indices(detectIndependentAnchors(flow([0, -10, -10, -11, -11, -12])), 'teal'),
		[0, 1]
	);
});

test('pulling away rearms only that side and still requires a strict rolling record', () => {
	const bars = flow([0, 10, 8, 9, 10]);
	assert.deepEqual(indices(detectIndependentAnchors(bars), 'red'), [0, 1]);
	assert.deepEqual(
		indices(detectIndependentAnchors(flow([0, 10, 8, 9, 10, 11])), 'red'),
		[0, 1, 5]
	);
});

test('the trigger uses perp-minus-spot, not price extremes or perpetual CVD alone', () => {
	const bars = flow([0, 5, -5]);
	bars[1].perpDelta = 20;
	bars[1].spotDelta = 15;
	bars[2].perpDelta = 10;
	bars[2].spotDelta = 20;
	const result = detectIndependentAnchors(bars);
	assert.equal(result.redAnchor.index, 1);
	assert.equal(result.tealAnchor.index, 2); // Perp buying grew, but spot buying grew more.
	const flat = flow([0, 0, 0]);
	flat[1].high = 500;
	flat[2].low = 1;
	assert.equal(detectIndependentAnchors(flat).redAnchor.initial, true);
	assert.equal(detectIndependentAnchors(flat).tealAnchor.initial, true);
});

test('band levels, unavailable bands and calendar resets cannot alter CVD decisions', () => {
	const bars = records();
	const before = detectIndependentAnchors(bars);
	for (const [i, bar] of bars.entries()) {
		Object.assign(bar, { bandSessionStart: i, vwap: null, upperBand: i * 100, lowerBand: 1 });
	}
	assert.deepEqual(detectIndependentAnchors(bars), before);
});

test('missing or incomplete flow cannot trigger or rearm; recovery first establishes a baseline', () => {
	for (const fields of [{ deltaComplete: false }, { perpDelta: null }, { spotDelta: NaN }]) {
		const bars = flow([0, 10, 5, 20, 25]);
		Object.assign(bars[2], fields);
		assert.deepEqual(indices(detectIndependentAnchors(bars), 'red'), [0, 1]);
		assert.equal(calculateIndependentVwapSignals(bars.slice(0, 3), 2).livePreviews.length, 0);
	}
});

test('invalid price or volume consumes the record without inventing a later start in that run', () => {
	for (const fields of [{ high: NaN }, { volume: 0 }, { close: null }]) {
		const bars = flow([0, 10, 11, 9, 12]);
		Object.assign(bars[1], fields);
		assert.deepEqual(indices(detectIndependentAnchors(bars), 'red'), [0, 4]);
	}
});

test('window expiry alone cannot trigger even when the score reaches an extreme', () => {
	const values = [10, 0, ...Array(CVD_WINDOW_BARS - 2).fill(5), 5, 6];
	const bars = flow(values);
	const scores = rollingCvd(bars);
	assert.equal(scores[CVD_WINDOW_BARS].score, 1); // The old 10 has expired.
	assert.equal(scores[CVD_WINDOW_BARS].previousMaxD, 5);
	const result = detectIndependentAnchors(bars);
	assert.deepEqual(indices(result, 'red'), [0, CVD_WINDOW_BARS + 1]);
});

test('previous extrema match a brute-force window that excludes the current observation', () => {
	const bars = flow(Array.from({ length: 1600 }, (_, i) => Math.sin(i / 19) * 100));
	const scores = rollingCvd(bars);
	for (let index = 0; index < scores.length; index++) {
		const previous = scores
			.slice(Math.max(0, index - CVD_WINDOW_BARS + 1), index)
			.map((s) => s.difference);
		assert.equal(scores[index].previousMaxD, previous.length ? Math.max(...previous) : null);
		assert.equal(scores[index].previousMinD, previous.length ? Math.min(...previous) : null);
	}
});

test('live breakout can withdraw, then commits on its own candle without an extra rejection', () => {
	const renderer = new IndependentAnchoredVwapRenderer();
	const bars = flow([0, 10, 5, 11]);
	const preview = renderer.calculate(bars);
	assert.equal(preview.redAnchor.index, 1);
	assert.equal(preview.livePreviews[0].index, 3);
	assert.equal(preview.livePreviews[0].status, 'breakout');
	assert.equal(preview.livePreviews[0].values[3], bars[3].high);
	bars[3].perpDelta = 4; // CVD 9 is below the previous record 10.
	assert.equal(renderer.calculate(bars).livePreviews.length, 0);
	bars[3].perpDelta = 6;
	assert.equal(renderer.calculate(bars).livePreviews[0].index, 3);
	const confirmed = renderer.calculate(flow([0, 10, 5, 11, 12]));
	assert.equal(confirmed.redAnchor.index, 3);
	assert.equal(confirmed.redAnchor.confirmedIndex, 3);
	assert.equal(confirmed.livePreviews.length, 0); // Continuing records do not restart again.
});

test('live incomplete coverage removes a preview even when OHLCV is unchanged', () => {
	const renderer = new IndependentAnchoredVwapRenderer();
	const bars = flow([0, -10]);
	assert.equal(renderer.calculate(bars).livePreviews[0].side, 'teal');
	bars[1].deltaComplete = false;
	assert.equal(renderer.calculate(bars).livePreviews.length, 0);
	bars[1].deltaComplete = true;
	assert.equal(renderer.calculate(bars).livePreviews[0].side, 'teal');
});

test('old flow corrections invalidate renderer decisions through the data revision', () => {
	const renderer = new IndependentAnchoredVwapRenderer();
	const bars = flow([0, 10, 5, 11, 12]);
	assert.equal(renderer.calculate(bars, { revision: 1 }).redAnchor.index, 3);
	bars[2].deltaComplete = false;
	assert.equal(renderer.calculate(bars, { revision: 2 }).redAnchor.index, 1);
});

test('confirmed decisions are prefix-causal and do not move to later price extremes', () => {
	const bars = records();
	const full = detectIndependentAnchors(bars);
	for (let length = 1; length <= bars.length; length++) {
		const prefix = calculateIndependentVwapSignals(bars.slice(0, length), length - 1);
		for (const side of ['red', 'teal']) {
			assert.deepEqual(
				prefix[`${side}Anchors`],
				full[`${side}Anchors`].filter((a) => a.index < length - 1)
			);
		}
	}
	bars[8].high = 999;
	assert.equal(detectIndependentAnchors(bars).redAnchor.index, 7);
});

test('red and cyan retain their high/low volume-weighted formulas and completed segments', () => {
	const bars = [
		{ high: 12, low: 8, close: 10, volume: 1 },
		{ high: 24, low: 16, close: 20, volume: 3 }
	];
	const cumulative = buildCumulativeColoredPrices(bars);
	assert.equal(redPriceSource(bars[0]), 12);
	assert.equal(tealPriceSource(bars[0]), 8);
	assert.equal(calculateAnchoredVwap(cumulative, 'red', 0, 1), 21);
	assert.equal(calculateAnchoredVwap(cumulative, 'teal', 0, 1), 14);
	const series = buildIndependentVwapSeries(bars, {
		redAnchor: { index: 0 },
		tealAnchor: { index: 1 }
	});
	assert.equal(series.redVwap[1], 21);
	assert.equal(series.tealVwap[1], 16);
	const original = calculateIndependentVwapSignals(records());
	const extended = calculateIndependentVwapSignals(
		flow([0, 10, 11, 11, 8, 9, 11, 12, 13, 0, -5, -6, -6, -4, -7, 15])
	);
	assert.deepEqual(extended.redVwap.slice(0, 15), original.redVwap);
});

test('lines break at restarts and markers use the breakout candle', () => {
	const bars = records();
	const signals = calculateIndependentVwapSignals(bars);
	const renderer = new IndependentAnchoredVwapRenderer();
	const moves = [];
	const ctx = {
		beginPath() {},
		stroke() {},
		moveTo(x) {
			moves.push(x);
		},
		lineTo() {}
	};
	renderer.renderSeries(
		ctx,
		signals.redVwap,
		0,
		bars.length - 1,
		{ indexToX: (i) => i },
		{ priceToY: (v) => v },
		{ y: 0 },
		'#ffffff',
		signals.redAnchors
	);
	assert.deepEqual(moves, [0, 1, 7]);
	const markers = [];
	renderer.renderSignalMarker = (_ctx, index) => markers.push(index);
	renderer.renderMarkers(ctx, signals.redAnchors, bars, 0, 14, {}, {}, {}, '#ffffff', 'red');
	assert.deepEqual(markers, [1, 7]);
});

test('empty and invalid history cannot produce anchors', () => {
	for (const bars of [[], flow([0, 10]).map((bar) => ({ ...bar, volume: 0 }))]) {
		assert.equal(detectIndependentAnchors(bars).redAnchor, null);
		assert.equal(detectIndependentAnchors(bars).tealAnchor, null);
	}
});
