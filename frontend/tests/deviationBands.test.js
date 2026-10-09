import assert from 'node:assert/strict';
import test from 'node:test';
import { DeviationBands } from '../src/lib/chart/renderers/DeviationBands.js';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
import { TimeScale } from '../src/lib/chart/core/TimeScale.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { historicalRowToBar } from '../src/lib/market/protocol.js';

const monday = Date.UTC(2026, 9, 5, 13, 30);
const band = (time) => ({
	time,
	vwap: 100,
	inner_upper: 102,
	outer_upper: 105,
	inner_lower: 98,
	outer_lower: 95
});
function context() {
	const paths = [],
		labels = [];
	let path;
	return {
		paths,
		labels,
		save() {},
		restore() {},
		rect() {},
		clip() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push(['move', x, y]);
		},
		lineTo(x, y) {
			path.push(['line', x, y]);
		},
		stroke() {
			paths.push(path);
		},
		fillText(...args) {
			labels.push(args);
		}
	};
}

test('all five band traces break at Monday 13:30 UTC, even without a missing candle', () => {
	const ctx = context();
	new DeviationBands().render(
		ctx,
		[-2, -1, 0, 1].map((i) => band(monday + i * 60_000)),
		(t) => (t - monday) / 60_000,
		(v) => v
	);
	assert.equal(ctx.paths.length, 5);
	for (const path of ctx.paths)
		assert.deepEqual(
			path.map(([command, x]) => [command, x]),
			[
				['move', -2],
				['line', -1],
				['move', 0],
				['line', 1]
			]
		);
});

test('missing band values break paths instead of connecting across the gap', () => {
	const ctx = context();
	const rows = [band(monday), { time: monday + 60_000 }, band(monday + 120_000)];
	new DeviationBands().render(
		ctx,
		rows,
		(t) => t,
		(v) => v
	);
	for (const path of ctx.paths)
		assert.deepEqual(
			path.map(([command]) => command),
			['move', 'move']
		);
});

test('hourly bands use the observation session when the reset falls inside a candle', () => {
	const minutes = [-90, -31, -30, 1].map((offset) =>
		historicalRowToBar({
			candle_open_time: monday + offset * 60_000,
			candle: { open: 100, high: 105, low: 95, close: 101 },
			bands: band(monday)
		})
	);
	const hours = aggregateCandles(minutes, '1h');
	assert.equal(hours.length, 2);
	assert.equal(hours[1].time, monday - 30 * 60_000);
	const renderer = new DeviationBands();
	assert.notEqual(renderer.sessionFor(hours[0]), renderer.sessionFor(hours[1]));
	const ctx = context();
	renderer.render(
		ctx,
		hours,
		(t) => t,
		(v) => v
	);
	assert.deepEqual(
		ctx.paths[0].map(([command]) => command),
		['move', 'move']
	);
});

test('latest guide sits three candles ahead with four signed percentages relative to VWAP', () => {
	const chart = Object.create(ChartRenderer.prototype);
	chart.dataSeries = {
		bars: [0, 1, 2].map((i) => ({
			time: monday + i * 60_000,
			vwap: 100,
			upperBand: 105,
			innerUpperBand: 102,
			innerLowerBand: 98,
			lowerBand: 95
		})),
		length: 3
	};
	chart.timeScale = new TimeScale({ width: 1000, rightMargin: 80 });
	chart.timeScale.setData(chart.dataSeries.bars);
	chart.bandsRenderer = new DeviationBands();
	chart.priceScale = { priceToY: (v) => 200 - v };
	chart.width = 1000;
	chart.rightMargin = 80;
	const ctx = context();
	chart.renderDeviationBands(ctx, chart.timeScale.getVisibleData(), { y: 0, height: 200 });
	const guideX = chart.timeScale.indexToX(5);
	assert.ok(
		Math.abs(guideX - chart.timeScale.indexToX(2) - 3 * chart.timeScale.getBarTotalWidth()) < 1e-9
	);
	assert.deepEqual(ctx.paths.at(-1), [
		['move', guideX, 95],
		['line', guideX, 105]
	]);
	assert.deepEqual(ctx.labels, [
		['5.00%', guideX + 6, 95],
		['2.00%', guideX + 6, 98],
		['-2.00%', guideX + 6, 102],
		['-5.00%', guideX + 6, 105]
	]);
	chart.bandsEnabled = true;
	chart.timeScale.setRange(-146, 4);
	chart.reserveBandLabelSpace();
	assert.ok(chart.timeScale.getChartWidth() - chart.timeScale.indexToX(5) >= 76 - 1e-9);
	chart.timeScale.setLogicalRange(-100, -50);
	chart.reserveBandLabelSpace();
	assert.deepEqual(chart.timeScale.logicalRange, { from: -100, to: -50 });
	const history = context();
	chart.renderDeviationBands(history, chart.timeScale.getVisibleData(), { y: 0, height: 200 });
	assert.equal(history.labels.length, 0);
});

test('rolling paths cross calendar resets but still break at unavailable observations', () => {
	const ctx = context();
	new DeviationBands({ rolling: true }).render(
		ctx,
		[band(monday - 60000), band(monday), { time: monday + 60000 }, band(monday + 120000)],
		(t) => t,
		(v) => v
	);
	for (const path of ctx.paths)
		assert.deepEqual(
			path.map(([command]) => command),
			['move', 'line', 'move']
		);
});
