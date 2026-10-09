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
	assert.equal(preview.livePreviews[0].values[3], redPriceSource(bars[3]));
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

test('red and cyan volume-weight their high/mid and mid/low sources and retain completed segments', () => {
	const bars = [
		{ high: 12, low: 8, close: 10, volume: 1 },
		{ high: 24, low: 16, close: 20, volume: 3 }
	];
	const cumulative = buildCumulativeColoredPrices(bars);
	assert.equal(redPriceSource(bars[0]), 11);
	assert.equal(tealPriceSource(bars[0]), 9);
	assert.equal(calculateAnchoredVwap(cumulative, 'red', 0, 1), 19.25);
	assert.equal(calculateAnchoredVwap(cumulative, 'teal', 0, 1), 15.75);
	const series = buildIndependentVwapSeries(bars, {
		redAnchor: { index: 0 },
		tealAnchor: { index: 1 }
	});
	assert.equal(series.redVwap[1], 19.25);
	assert.equal(series.tealVwap[1], 18);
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

test('micro records can restart independently inside an unchanged macro range on any timeframe', () => {
	for (const sign of [1, -1]) {
		const bars = flow([100, 0, ...Array(143).fill(5), 6].map((v) => sign * v));
		const side = sign === 1 ? 'red' : 'teal';
		for (const interval of [60000, 300000, 900000, 3600000]) {
			bars.forEach((bar, i) => (bar.time = i * interval));
			const micro = calculateIndependentVwapSignals(bars, bars.length, 144);
			const macro = calculateIndependentVwapSignals(bars, bars.length, 1440);
			assert.equal(micro[`${side}Anchor`].index, 145);
			assert.equal(macro[`${side}Anchor`].index, 0);
			assert.equal(micro[`${side}Anchor`].previousCvdExtreme, sign * 5);
		}
	}
});

function recovery(buy = true) {
	const bars = flow([0, -10, -8, -6]);
	for (const bar of bars) Object.assign(bar, { open: 101, high: 110, low: 100, close: 101 });
	Object.assign(bars[1], { close: 100 });
	Object.assign(bars[2], { low: 99, close: 103 });
	Object.assign(bars[3], { low: 98, close: 104 });
	if (!buy)
		for (const bar of bars) {
			const { high, low } = bar;
			Object.assign(bar, {
				open: 200 - bar.open,
				high: 200 - low,
				low: 200 - high,
				close: 200 - bar.close,
				perpDelta: -bar.perpDelta
			});
		}
	return bars;
}

test('CVD recovery and VWAP retest together produce one setup per anchor, symmetrically', () => {
	for (const buy of [true, false])
		for (const window of [144, 1440]) {
			const bars = recovery(buy);
			const signals = calculateIndependentVwapSignals(bars, bars.length, window);
			assert.equal(signals.entries.length, 1);
			assert.deepEqual(
				signals.entries.map((e) => [e.index, e.anchorIndex, e.direction, e.status]),
				[[2, 1, buy ? 'buy' : 'sell', 'confirmed']]
			);
			assert.equal(signals.liveEntries.length, 0);
			assert.equal(signals.entries[0].referenceVwap, buy ? 102.5 : 97.5);
		}
});

test('an extreme alone, flow alone, price alone, or incomplete data cannot qualify an entry', () => {
	for (const buy of [true, false]) {
		const base = recovery(buy).slice(0, 3);
		assert.equal(calculateIndependentVwapSignals(base.slice(0, 2)).entries.length, 0);
		const noTouch = structuredClone(base);
		noTouch[1].close = buy ? 103 : 97;
		noTouch[2].close = buy ? 104 : 96;
		if (buy) noTouch[2].low = 103;
		else noTouch[2].high = 97;
		assert.equal(calculateIndependentVwapSignals(noTouch).entries.length, 0);
		for (const patch of [{ perpDelta: 0 }, { deltaComplete: false }, { volume: 0 }]) {
			const bars = structuredClone(base);
			Object.assign(bars[2], patch);
			assert.equal(calculateIndependentVwapSignals(bars).entries.length, 0);
		}
		const missing = structuredClone(base);
		missing[1].deltaComplete = false;
		assert.equal(calculateIndependentVwapSignals(missing).entries.length, 0);
	}
});

test('setup previews withdraw on live price or flow changes and confirm only on close', () => {
	for (const window of [144, 1440]) {
		const renderer = new IndependentAnchoredVwapRenderer({ windowBars: window });
		const bars = recovery().slice(0, 3);
		assert.equal(renderer.calculate(bars).entries.length, 0);
		assert.equal(renderer.calculate(bars).liveEntries[0].direction, 'buy');
		bars[2].close = 99;
		assert.equal(renderer.calculate(bars).liveEntries.length, 0);
		bars[2].close = 103;
		bars[2].perpDelta = 0;
		assert.equal(renderer.calculate(bars).liveEntries.length, 0);
		bars[2].perpDelta = 2;
		assert.equal(renderer.calculate(bars).liveEntries.length, 1);
		bars.push(recovery()[3]);
		assert.equal(renderer.calculate(bars).entries[0].index, 2);
		assert.equal(renderer.calculate(bars).liveEntries.length, 0);
	}
});

test('micro and macro confirmations and setups are prefix-causal after window expiry', () => {
	const bars = flow(Array.from({ length: 350 }, (_, i) => Math.sin(i / 12) * 30 + i / 10));
	for (const window of [144, 1440]) {
		const full = calculateIndependentVwapSignals(bars, bars.length, window);
		for (const length of [2, 50, 143, 144, 145, 200, 349]) {
			const prefix = calculateIndependentVwapSignals(bars.slice(0, length), length - 1, window);
			for (const side of ['red', 'teal'])
				assert.deepEqual(
					prefix[`${side}Anchors`],
					full[`${side}Anchors`].filter((a) => a.index < length - 1)
				);
			assert.deepEqual(
				prefix.entries,
				full.entries.filter((e) => e.index < length - 1)
			);
		}
	}
});

test('a micro live record never mutates macro anchors or its renderer cache', () => {
	const bars = flow([100, 0, ...Array(143).fill(5), 6]);
	const micro = new IndependentAnchoredVwapRenderer({ windowBars: 144 });
	const macro = new IndependentAnchoredVwapRenderer();
	const before = macro.calculate(bars);
	assert.equal(micro.calculate(bars).livePreviews[0].side, 'red');
	assert.equal(before.livePreviews.length, 0);
	assert.equal(macro.calculate(bars), before);
});

test('colored sources stay inside their respective candle halves and do not depend on close', () => {
	const bar = { high: 120, low: 80 };
	assert.equal(redPriceSource(bar), 110);
	assert.equal(tealPriceSource(bar), 90);
	for (const close of [80, 100, 120]) {
		assert.equal(redPriceSource({ ...bar, close }), 110);
		assert.equal(tealPriceSource({ ...bar, close }), 90);
	}
	for (const invalid of [
		{ high: 80, low: 120 },
		{ high: 120, low: null },
		{ high: NaN, low: 80 }
	]) {
		assert.equal(redPriceSource(invalid), null);
		assert.equal(tealPriceSource(invalid), null);
	}
});

test('entry eligibility expires at its own scale while the anchored line remains visible', () => {
	for (const age of [143, 144]) {
		const bars = flow([0, -10, ...Array(age - 1).fill(-10), -8]);
		for (const bar of bars) Object.assign(bar, { open: 101, high: 110, low: 100, close: 101 });
		Object.assign(bars.at(-1), { low: 99, close: 103 });
		const micro = calculateIndependentVwapSignals(bars, bars.length, 144);
		const macro = calculateIndependentVwapSignals(bars, bars.length, 1440);
		assert.equal(micro.entries.filter((e) => e.direction === 'buy').length, age < 144 ? 1 : 0);
		assert.equal(macro.entries.filter((e) => e.direction === 'buy').length, 1);
		assert.ok(Number.isFinite(micro.tealVwap.at(-1)));
	}
});

test('micro and macro entry labels remain separated inside the price pane near either edge', () => {
	for (const buy of [true, false]) {
		const labels = [];
		const ctx = {
			save() {},
			restore() {},
			setLineDash() {},
			beginPath() {},
			moveTo() {},
			lineTo() {},
			closePath() {},
			stroke() {},
			fill() {},
			measureText: () => ({ width: 130 }),
			fillText: (text, x, y) => labels.push({ text, x, y })
		};
		const panel = { y: 30, height: 400 };
		for (const [scaleLabel, markerOffset] of [
			['MACRO', 11],
			['MICRO', 34]
		]) {
			const renderer = new IndependentAnchoredVwapRenderer({ markerOffset });
			renderer.renderEntry(
				ctx,
				{ index: 0, direction: buy ? 'buy' : 'sell', status: 'live' },
				[{ low: 100, high: 110 }],
				0,
				0,
				{ indexToX: () => 390 },
				{ priceToY: () => (buy ? 395 : 5) },
				panel,
				400,
				scaleLabel
			);
		}
		for (const label of labels) {
			assert.ok(label.y >= panel.y + 10 && label.y <= panel.y + panel.height - 10);
			assert.ok(label.x <= 333);
		}
		assert.ok(Math.abs(labels[0].y - labels[1].y) >= 20);
	}
});
