import test from 'node:test';
import assert from 'node:assert/strict';
import {
	rollingCvd,
	imbalanceColor,
	CVD_WINDOW_MS,
	tradeDeltaToBar
} from '../src/lib/indicators/rollingCvd.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { historicalRowToBar } from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';

const DAY = 86_400_000;
const candle = (time, perp, spot = 0, interval = DAY) => ({
	time,
	open: 1,
	high: 1,
	low: 1,
	close: 1,
	perpDelta: perp,
	spotDelta: spot,
	deltaComplete: true,
	deltaEndTime: time + interval
});

test('scores two weeks of candles using only each candle’s trailing seven-day path', () => {
	const bars = [10, -8, 4, -3, 2, -1, 1, -2, 0, 0, 0, 0, 0, 0].map((delta, i) =>
		candle(i * DAY, delta)
	);
	const results = rollingCvd(bars);
	assert.equal(results.length, 14);
	assert.equal(results[0].minD, 0);
	assert.equal(results[0].score, 1);
	assert.equal(results[6].difference, 5);
	assert.equal(results[6].minD, 0);
	assert.equal(results[6].maxD, 10);
	assert.equal(results[6].score, 0);
	// At seven days, expire +10 and rebase the same path to zero.
	assert.equal(results[7].difference, -7);
	assert.equal(results[7].minD, -8);
	assert.equal(results[7].maxD, 0);
	assert.equal(results[7].score, -0.75);
	// At the end of the retained history, only day seven's -2 remains.
	assert.equal(results[13].difference, -2);
	assert.equal(results[13].minD, -2);
	assert.equal(results[13].maxD, 0);
	assert.equal(results[13].score, -1);
});

test('flat paths, one-sided paths, and linear opacity examples', () => {
	assert.equal(rollingCvd([candle(0, 3, 3)])[0].score, 0);
	assert.equal(rollingCvd([candle(0, 0, 3)])[0].score, -1);
	assert.equal(imbalanceColor(1), 'rgba(255, 51, 51, 1)');
	for (const score of [0, null, NaN, Infinity]) {
		assert.equal(imbalanceColor(score), 'rgba(0, 0, 0, 0)');
	}
	for (const magnitude of [0.25, 0.5, 0.6, 0.7, 0.8, 0.9]) {
		for (const sign of [-1, 1]) {
			const color = imbalanceColor(sign * magnitude);
			assert.ok(color.startsWith(sign > 0 ? 'rgba(255, 51, 51, ' : 'rgba(0, 102, 255, '));
			const opacity = Number(color.slice(color.lastIndexOf(',') + 1, -1));
			assert.equal(opacity, magnitude);
		}
	}
	assert.equal(imbalanceColor(-1), 'rgba(0, 102, 255, 1)');
	assert.equal(imbalanceColor(2), imbalanceColor(1));
	assert.equal(imbalanceColor(-2), imbalanceColor(-1));
});

test('matches an independent path reconstruction through expiry, gaps, and mixed spot/perp flow', () => {
	const bars = Array.from({ length: 1000 }, (_, i) =>
		candle(i * 3_600_000, ((i * 17) % 41) - 20, ((i * 23) % 53) - 26, 3_600_000)
	);
	bars.splice(90, 3);
	const results = rollingCvd(bars);
	for (let i = 0; i < bars.length; i++) {
		const window = bars.slice(0, i + 1).filter((bar) => bar.time > bars[i].time - CVD_WINDOW_MS);
		const path = [0];
		for (const bar of window) path.push(path.at(-1) + bar.perpDelta - bar.spotDelta);
		const minD = Math.min(...path);
		const maxD = Math.max(...path);
		assert.equal(results[i].difference, path.at(-1));
		assert.equal(results[i].minD, minD);
		assert.equal(results[i].maxD, maxD);
		assert.equal(
			results[i].score,
			maxD === minD ? 0 : (2 * (path.at(-1) - minD)) / (maxD - minD) - 1
		);
	}
});

test('live replacements are idempotent and future extremes never recolor earlier candles', () => {
	const series = new DataSeries();
	series.loadBars([candle(0, 10), candle(DAY, -2)]);
	const before = rollingCvd(series.bars);
	series.updateIndicators(DAY, { perpDelta: -5 });
	const revised = rollingCvd(series.bars);
	assert.equal(revised.at(-1).difference, 5);
	series.updateIndicators(DAY, { perpDelta: -5 });
	assert.deepEqual(rollingCvd(series.bars), revised);
	series.addBar(candle(2 * DAY, 1_000_000));
	assert.deepEqual(rollingCvd(series.bars).slice(0, 2), revised);
	assert.deepEqual(before[0], revised[0]);
});

test('short and partial history scores immediately using available deltas across gaps', () => {
	const bars = [candle(0, 10), candle(DAY, 99), candle(3 * DAY, -5)];
	bars[0].deltaComplete = false;
	bars[1].spotDelta = null;
	bars[2].deltaComplete = false;
	const results = rollingCvd(bars);
	assert.equal(results[0].score, 1);
	assert.equal(results[1].score, null);
	assert.equal(results[2].difference, 5);
	assert.equal(results[2].minD, 0);
	assert.equal(results[2].maxD, 10);
	assert.equal(results[2].score, 0);
});

test('wire deltas survive history, live merges, storage, and timeframe aggregation', () => {
	const first = historicalRowToBar({
		candle_open_time: 0,
		candle: { open: 1, high: 1, low: 1, close: 1 },
		trade_delta: { perp: 100, spot: -20, complete: true }
	});
	const second = {
		...candle(60_000, 0, 0, 60_000),
		...tradeDeltaToBar({ perp: -10, spot: 30, complete: true }, 60_000)
	};
	const merged = mergeHistoricalAndLiveBars(
		[first],
		[second],
		new Map([[60_000, tradeDeltaToBar({ perp: -15, spot: 30, complete: true }, 60_000)]])
	);
	const series = new DataSeries();
	series.loadBars(merged);
	const aggregate = aggregateCandles(series.bars, '5m')[0];
	assert.equal(aggregate.perpDelta, 85);
	assert.equal(aggregate.spotDelta, 10);
	assert.equal(aggregate.deltaComplete, true);
	assert.equal(aggregate.deltaEndTime, 120_000);
	assert.equal(tradeDeltaToBar(null, 0).perpDelta, null);
	second.time = 180_000;
	assert.equal(aggregateCandles([first, second], '5m')[0].deltaComplete, false);
});

test('background fills candle slots and panel height before the thin OI line', () => {
	const series = new DataSeries();
	series.loadBars([
		{ ...candle(0, 10), openInterest: 100 },
		{ ...candle(DAY, -15), openInterest: 110 }
	]);
	const indicator = new OpenInterestCvdRenderer();
	indicator.setDataSeries(series);
	let visible = { data: series.bars, fromIndex: 0 };
	indicator.setTimeScale({
		getVisibleData: () => visible,
		getBarTotalWidth: () => 20,
		indexToX: (i) => 10 + i * 20
	});
	indicator.updateRange();
	const draws = [];
	const ctx = {
		save() {},
		restore() {},
		beginPath() {},
		rect() {},
		clip() {},
		moveTo() {},
		lineTo() {},
		setLineDash() {},
		fillRect(x, y, width, height) {
			draws.push({ kind: 'fill', x, y, width, height, color: this.fillStyle });
		},
		stroke() {
			draws.push({ kind: 'line', color: this.strokeStyle, width: this.lineWidth });
		}
	};
	indicator.renderValues(ctx, 0, 50, 200, 100, visible);
	assert.deepEqual(draws.slice(0, 2), [
		{ kind: 'fill', x: 0, y: 50, width: 20, height: 100, color: imbalanceColor(1) },
		{ kind: 'fill', x: 20, y: 50, width: 20, height: 100, color: imbalanceColor(-1) }
	]);
	assert.deepEqual(draws.slice(2), [{ kind: 'line', color: '#ffffff', width: 1 }]);
	assert.equal(draws.length, 3); // Short history draws the background and OI without a status overlay.
	const scores = indicator.results;
	visible = { data: [series.bars[1]], fromIndex: 1 };
	indicator.updateScores();
	assert.equal(indicator.results, scores); // Panning never changes historical normalization.
	series.updateIndicators(DAY, { perpDelta: -5 });
	indicator.updateScores();
	assert.equal(indicator.results.at(-1).score, 0);
});
