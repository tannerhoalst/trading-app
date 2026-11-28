import test from 'node:test';
import assert from 'node:assert/strict';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
test('display patches retain series and previous scores until the time structure changes', () => {
	const series = new DataSeries();
	series.loadBars(
		Array.from({ length: 20000 }, (_, i) => ({
			time: i * 60000,
			close: 100,
			rollingCvd: { score: i }
		}))
	);
	const bars = series.bars,
		first = bars[0];
	assert.equal(
		series.applyPatch([{ ...bars.at(-1), close: 101, rollingCvd: { score: 3 } }]),
		false
	);
	assert.equal(series.bars, bars);
	assert.equal(series.bars[0], first);
	assert.equal(series.bars.at(-1).rollingCvd.score, 3);
	assert.equal(series.applyPatch([{ time: 20000 * 60000, close: 102 }], [0]), true);
	assert.equal(series.getBarByTime(0), null);
	assert.equal(series.getLastBar().close, 102);
});

test('offscreen corrections are stored immediately and only drawing dependencies repaint', () => {
	const dataSeries = new DataSeries();
	dataSeries.loadBars(Array.from({ length: 60 }, (_, i) => ({ time: i * 60000, close: 1 })));
	let paints = 0;
	const renderer = {
		dataSeries,
		timeScale: { getVisibleData: () => ({ fromIndex: 20, toIndex: 40 }) },
		render: () => paints++
	};
	const patch = (i, overlays = false) =>
		ChartRenderer.prototype.patchData.call(renderer, [{ time: i * 60000, close: 2 }], [], overlays);
	patch(8);
	assert.equal(dataSeries.bars[8].close, 2);
	assert.equal(paints, 0);
	for (const i of [19, 20, 40, 41, 58, 59]) patch(i);
	patch(8, true);
	assert.equal(paints, 7);
});
