import test from 'node:test';
import assert from 'node:assert/strict';
import {
	rollingCvd,
	imbalanceColor,
	imbalanceOpacity,
	CVD_WINDOW_BARS,
	tradeDeltaToBar
} from '../src/lib/indicators/rollingCvd.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { historicalRowToBar } from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';

const close = (actual, expected, tolerance = 1e-9) =>
	assert.ok(
		Math.abs(actual - expected) <= tolerance * Math.max(1, Math.abs(expected)),
		`${actual} != ${expected}`
	);

const referenceZ = (values) => {
	const mean = values.reduce((sum, value) => sum + value, 0) / values.length;
	const std = Math.sqrt(
		values.reduce((sum, value) => sum + (value - mean) ** 2, 0) / values.length
	);
	return std ? (values.at(-1) - mean) / std : 0;
};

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

test('short history uses all observed cumulative values without a calendar cutoff', () => {
	const bars = [10, -8, 4, -3, 2, -1, 1, -2, 0, 0, 0, 0, 0, 0].map((delta, i) =>
		candle(i * DAY, delta)
	);
	const results = rollingCvd(bars);
	assert.equal(results.length, 14);
	assert.equal(results[0].minD, 10); // No synthetic zero baseline.
	assert.equal(results[0].score, 0); // Single observed value: flat range.
	assert.equal(results[4].difference, 5);
	assert.equal(results[4].minD, 2);
	assert.equal(results[4].maxD, 10);
	close(results[4].meanD, 5.2);
	close(results[4].score, referenceZ([10, 2, 6, 3, 5]));
	// Elapsed time alone does not expire the original extreme.
	assert.equal(results[5].difference, 4);
	assert.equal(results[5].minD, 2);
	assert.equal(results[5].maxD, 10);
	close(results[5].score, referenceZ([10, 2, 6, 3, 5, 4]));
	assert.equal(results[13].difference, 3);
	assert.equal(results[13].minD, 2);
	assert.equal(results[13].maxD, 10);
	close(results[13].meanD, 4);
	close(results[13].score, referenceZ([10, 2, 6, 3, 5, 4, 5, 3, 3, 3, 3, 3, 3, 3]));
});

test('distribution observations expire after exactly 2016 candles on every selectable timeframe', () => {
	assert.equal(CVD_WINDOW_BARS, 2016);
	for (const minutes of [1, 5, 15, 30, 60]) {
		const interval = minutes * 60_000;
		const count = 2016;
		const bars = Array.from({ length: count + 1 }, (_, i) =>
			candle(i * interval, i === 0 ? 10 : i === 1 ? -8 : 0, 0, interval)
		);
		const results = rollingCvd(bars);
		close(results[count - 1].score, -1 / Math.sqrt(count - 1));
		assert.equal(results[count].score, 0);
		assert.equal(results[count].difference, 2);
	}
});

test('missing candle slots count toward expiry without inventing imbalance observations', () => {
	const missing = Array.from({ length: 2016 }, (_, i) => ({
		...candle((i + 1) * 60_000, 0),
		spotDelta: null
	}));
	const results = rollingCvd([candle(0, 10), ...missing, candle(2017 * 60_000, -5)]);
	assert.equal(results[2015].minD, 10);
	assert.equal(results[2016].minD, null);
	assert.equal(results[2016].maxD, null);
	assert.equal(results[2016].score, null);
	assert.equal(results[2017].difference, 5);
	assert.equal(results[2017].minD, 5);
	assert.equal(results[2017].maxD, 5);
	assert.equal(results[2017].score, 0);
});

test('flat paths, one-sided paths, and subdued background opacity', () => {
	assert.equal(rollingCvd([candle(0, 3, 3)])[0].score, 0);
	assert.equal(rollingCvd([candle(0, 0, 3)])[0].score, 0);
	assert.equal(rollingCvd([candle(0, 0), candle(DAY, -3)])[1].score, -1);
	assert.equal(rollingCvd([candle(0, 0), candle(DAY, 3)])[1].score, 1);
	for (const score of [-1, -0.5, 0, 0.5, 1, null, NaN, Infinity]) {
		assert.equal(imbalanceColor(score), 'rgba(0, 0, 0, 0)');
	}
	for (const [magnitude, opacity] of [
		[1.5, 1 / 6],
		[2, 0.25],
		[3, 1 / 3],
		[5, 0.4]
	]) {
		for (const sign of [-1, 1]) close(imbalanceOpacity(sign * magnitude), opacity);
	}
	assert.equal(imbalanceColor(2), 'rgba(208, 32, 48, 0.25)');
	assert.equal(imbalanceColor(-2), 'rgba(37, 150, 190, 0.25)');
	assert.ok(imbalanceOpacity(3) > imbalanceOpacity(2));
	assert.ok(imbalanceOpacity(1000) < 0.5);
});

test('matches independently computed cumulative imbalance distribution through expiry and gaps', () => {
	const bars = Array.from({ length: 3500 }, (_, i) =>
		candle(i * 3_600_000, ((i * 17) % 41) - 20, ((i * 23) % 53) - 26, 3_600_000)
	);
	bars.splice(90, 3);
	bars[450].spotDelta = null;
	const results = rollingCvd(bars);
	let cumulative = 0;
	const observations = bars.map((bar) => {
		const available = Number.isFinite(bar.perpDelta) && Number.isFinite(bar.spotDelta);
		if (available) cumulative += bar.perpDelta - bar.spotDelta;
		return { time: bar.time, raw: available ? cumulative : null };
	});
	for (let i = 0; i < bars.length; i++) {
		const window = observations
			.slice(Math.max(0, i - 2015), i + 1)
			.filter((bar) => bar.raw !== null)
			.map((bar) => bar.raw);
		const minD = Math.min(...window);
		const maxD = Math.max(...window);
		const raw = observations[i].raw;
		assert.equal(results[i].difference, raw);
		assert.equal(results[i].minD, minD);
		assert.equal(results[i].maxD, maxD);
		const mean = window.reduce((sum, value) => sum + value, 0) / window.length;
		const std = Math.sqrt(
			window.reduce((sum, value) => sum + (value - mean) ** 2, 0) / window.length
		);
		close(results[i].meanD, mean);
		close(results[i].stdD, std);
		if (raw === null) {
			assert.equal(results[i].score, null);
			assert.equal(results[i].zScore, null);
		} else {
			close(results[i].zScore, std ? (raw - mean) / std : 0);
			close(results[i].score, std ? (raw - mean) / std : 0);
		}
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
	assert.equal(results[0].score, 0);
	assert.equal(results[1].score, null);
	assert.equal(results[2].difference, 5);
	assert.equal(results[2].minD, 5);
	assert.equal(results[2].maxD, 10);
	assert.equal(results[2].score, -1);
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

test('gradient background fills the panel height before the thin white OI line', () => {
	const series = new DataSeries();
	series.loadBars([
		{
			...candle(0, 10),
			openInterest: 100,
			openInterestOhlc: { open: 95, high: 105, low: 90, close: 100, coverage_complete: true }
		},
		{
			...candle(DAY, 5),
			openInterest: 110,
			openInterestOhlc: { open: 100, high: 115, low: 95, close: 110, coverage_complete: true }
		},
		{
			...candle(2 * DAY, -10),
			openInterest: 105,
			openInterestOhlc: { open: 110, high: 115, low: 100, close: 105, coverage_complete: true }
		}
	]);
	const indicator = new OpenInterestCvdRenderer();
	indicator.setDataSeries(series);
	let visible = { data: series.bars, fromIndex: 0 };
	indicator.setTimeScale({
		getVisibleData: () => visible,
		getBarTotalWidth: () => 20,
		getBarWidth: () => 18,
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
		strokeRect() {},
		createLinearGradient() {
			return { addColorStop() {} };
		},
		fillRect(x, y, width, height) {
			draws.push({ kind: 'fill', x, y, width, height, color: this.fillStyle });
		},
		stroke() {
			draws.push({ kind: 'line', color: this.strokeStyle, width: this.lineWidth });
		}
	};
	indicator.renderValues(ctx, 0, 50, 200, 100, visible);
	assert.deepEqual(
		{ ...draws[0], color: 'gradient' },
		{ kind: 'fill', x: 0, y: 50, width: 60, height: 100, color: 'gradient' }
	);
	assert.equal(typeof draws[0].color.addColorStop, 'function');
	assert.deepEqual(draws.slice(1), [
		{ kind: 'line', color: '#ffffff', width: 1 },
		{ kind: 'line', color: '#ffffff', width: 1 }
	]);

	const scores = indicator.results;
	visible = { data: [series.bars[1]], fromIndex: 1 };
	indicator.updateScores();
	assert.equal(indicator.results, scores); // Panning never changes historical normalization.
	series.updateIndicators(2 * DAY, { perpDelta: -2.5 });
	indicator.updateScores();
	assert.equal(indicator.results.at(-1).score, 0);
});

test('CVD coverage counts expire missing and partial samples without claiming complete warmup', () => {
	const bars = Array.from({ length: 7 }, (_, i) => ({
		...candle(i * 60000, 1),
		deltaComplete: true
	}));
	bars[1].perpDelta = null;
	bars[2].deltaComplete = false;
	const results = rollingCvd(bars, 3);
	assert.equal(results[1].score, null);
	assert.deepEqual(
		results.map((r) => [r.windowCount, r.sampleCount, r.partial]),
		[
			[1, 1, true],
			[2, 1, true],
			[3, 2, true],
			[3, 2, true],
			[3, 3, true],
			[3, 3, false],
			[3, 3, false]
		]
	);
});

test('brightness uses actual z-scores without normalizing to the largest observation', () => {
	const results = rollingCvd(
		[0, 10, 20, 30, 100].map((value, i, values) => candle(i * DAY, value - (values[i - 1] ?? 0)))
	);
	const last = results.at(-1);
	close(last.meanD, 32);
	close(last.score, referenceZ([0, 10, 20, 30, 100]));
	assert.equal(last.score, last.zScore);
	const tail = rollingCvd(
		[0, 10, 20, 30, 100, 32].map((value, i, values) =>
			candle(i * DAY, value - (values[i - 1] ?? 0))
		)
	);
	assert.equal(tail.at(-1).score, 0);
	assert.equal(imbalanceColor(tail.at(-1).score), 'rgba(0, 0, 0, 0)');
	const mirrored = rollingCvd([0, -10, -10, -10, -70].map((delta, i) => candle(i * DAY, delta)));
	close(mirrored.at(-1).score, -last.score);
	close(mirrored.at(-1).zScore, -last.zScore);
	const spike = rollingCvd(
		[...Array(20).fill(0), 100].map((delta, i) => candle(i * DAY, delta))
	).at(-1);
	assert.ok(spike.zScore > 2);
	close(spike.score, Math.sqrt(20));
	assert.ok(imbalanceOpacity(spike.score) > imbalanceOpacity(last.score));
	assert.ok(imbalanceOpacity(spike.score) < 0.5);
});

test('large cumulative offsets and expired outliers retain finite centered moments', () => {
	const deltas = [1e12, 1, -2, 3, -1, 1, -2, 1, 0, 0, 0, 0];
	const ordinary = rollingCvd(
		deltas.map((d, i) => candle(i * DAY, i ? d : 0)),
		4
	);
	const shifted = rollingCvd(
		deltas.map((d, i) => candle(i * DAY, d)),
		4
	);
	for (let i = 0; i < shifted.length; i++) {
		close(shifted[i].score, ordinary[i].score, 2e-4);
		close(shifted[i].stdD, ordinary[i].stdD, 2e-4);
	}
	const expired = rollingCvd(
		[1e12, -1e12, 0, 0, 0, 0].map((d, i) => candle(i * DAY, d)),
		3
	).at(-1);
	assert.equal(expired.stdD, 0);
	assert.equal(expired.zScore, 0);
	assert.equal(expired.score, 0);
});
