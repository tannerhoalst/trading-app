import assert from 'node:assert/strict';
import test from 'node:test';
import { RollingBandsRenderer } from '../src/lib/chart/renderers/RollingBandsRenderer.js';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
import { TimeScale } from '../src/lib/chart/core/TimeScale.js';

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
		fillRect() {},
		measureText(text) {
			return { width: text.length * 6 };
		},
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

test('missing band values break paths instead of connecting across the gap', () => {
	const ctx = context();
	const rows = [band(monday), { time: monday + 60_000 }, band(monday + 120_000)];
	new RollingBandsRenderer().render(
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

test('latest guide sits three candles ahead with four signed percentages relative to VWAP', () => {
	const chart = Object.create(ChartRenderer.prototype);
	chart.dataSeries = {
		bars: [0, 1, 2].map((i) => ({
			time: monday + i * 60_000,
			rollingBands: {
				vwap: 100,
				upperBand: 105,
				innerUpperBand: 102,
				innerLowerBand: 98,
				lowerBand: 95
			}
		})),
		length: 3
	};
	chart.timeScale = new TimeScale({ width: 1000, rightMargin: 80 });
	chart.timeScale.setData(chart.dataSeries.bars);
	chart.rollingBandsRenderer = new RollingBandsRenderer();
	chart.priceScale = { priceToY: (v) => 200 - v };
	chart.width = 1000;
	chart.rightMargin = 80;
	const ctx = context();
	chart.renderRollingBands(ctx, chart.timeScale.getVisibleData(), { y: 0, height: 200 });
	const guideX = chart.timeScale.indexToX(5);
	assert.ok(
		Math.abs(guideX - chart.timeScale.indexToX(2) - 3 * chart.timeScale.getBarTotalWidth()) < 1e-9
	);
	assert.deepEqual(ctx.paths.at(-1), [
		['move', guideX, 95],
		['line', guideX, 105]
	]);
	assert.deepEqual(ctx.labels.slice(0, 4), [
		['5.00%', guideX + 6, 95],
		['2.00%', guideX + 6, 98],
		['-2.00%', guideX + 6, 102],
		['-5.00%', guideX + 6, 105]
	]);
	chart.rollingBandsEnabled = true;
	chart.timeScale.setRange(-146, 4);
	chart.reserveBandLabelSpace();
	assert.ok(chart.timeScale.getChartWidth() - chart.timeScale.indexToX(5) >= 76 - 1e-9);
	chart.timeScale.setLogicalRange(-100, -50);
	chart.reserveBandLabelSpace();
	assert.deepEqual(chart.timeScale.logicalRange, { from: -100, to: -50 });
	const history = context();
	chart.renderRollingBands(history, chart.timeScale.getVisibleData(), { y: 0, height: 200 });
	assert.equal(history.labels.filter(([label]) => label.endsWith('%')).length, 0);
});

test('rolling paths cross calendar resets but still break at unavailable observations', () => {
	const ctx = context();
	new RollingBandsRenderer().render(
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
