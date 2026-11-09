import test from 'node:test';
import assert from 'node:assert/strict';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';
test('display patches retain series and score arrays until the time structure changes', () => {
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
	const renderer = new OpenInterestCvdRenderer();
	renderer.dataSeries = series;
	renderer.updateScores();
	const scores = renderer.results;
	assert.equal(
		series.applyPatch([{ ...bars.at(-1), close: 101, rollingCvd: { score: 3 } }]),
		false
	);
	renderer.updateScores();
	assert.equal(series.bars, bars);
	assert.equal(series.bars[0], first);
	assert.equal(renderer.results, scores);
	assert.equal(scores.at(-1).score, 3);
	assert.equal(series.applyPatch([{ time: 20000 * 60000, close: 102 }], [0]), true);
	assert.equal(series.getBarByTime(0), null);
	assert.equal(series.getLastBar().close, 102);
});
