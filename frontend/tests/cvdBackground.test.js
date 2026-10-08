import test from 'node:test';
import assert from 'node:assert/strict';
import { renderCvdBackground } from '../src/lib/chart/renderers/CvdBackground.js';

function render(scores, from = 0, count = scores.length) {
	const fills = [];
	const ctx = {
		createLinearGradient(left, _y0, right) {
			return {
				stops: [],
				addColorStop(offset, color) {
					this.stops.push({
						x: left + offset * (right - left),
						color: color.match(/[\d.]+/g).map((channel) => Number(Number(channel).toFixed(3)))
					});
				}
			};
		},
		fillRect(x, y, width, height) {
			fills.push({ x, y, width, height, stops: this.fillStyle.stops });
		}
	};
	renderCvdBackground(
		ctx,
		scores.map((score) => ({ score })),
		{ getBarTotalWidth: () => 20, indexToX: (index) => 10 + index * 20 },
		{ fromIndex: from, data: scores.slice(from, from + count) },
		50,
		100
	);
	return fills;
}

test('same-sign scores preserve center brightness and hold the outer half-candle colors', () => {
	assert.deepEqual(render([0.25, 1]), [
		{
			x: 0,
			y: 50,
			width: 40,
			height: 100,
			stops: [
				{ x: 0, color: [11.475, 4.838, 5.456] },
				{ x: 10, color: [11.475, 4.838, 5.456] },
				{ x: 30, color: [91.8, 38.7, 43.65] },
				{ x: 40, color: [91.8, 38.7, 43.65] }
			]
		}
	]);
});

test('unequal red/teal scores cross black at the interpolated zero rather than the midpoint', () => {
	const stops = render([0.25, -1])[0].stops;
	assert.deepEqual(stops, [
		{ x: 0, color: [11.475, 4.838, 5.456] },
		{ x: 10, color: [11.475, 4.838, 5.456] },
		{ x: 14, color: [0, 0, 0] },
		{ x: 30, color: [30.15, 68.85, 74.25] },
		{ x: 40, color: [30.15, 68.85, 74.25] }
	]);
	assert.deepEqual(render([-0.25, 1])[0].stops[2], { x: 14, color: [0, 0, 0] });
});

test('zero scores are neutral observations; unavailable candles leave their entire slot empty', () => {
	const fills = render([1, null, -1, 0]);
	assert.deepEqual(
		fills.map(({ x, width }) => ({ x, width })),
		[
			{ x: 0, width: 20 },
			{ x: 40, width: 40 }
		]
	);
	assert.deepEqual(fills[1].stops.at(-2), { x: 70, color: [0, 0, 0] });
	assert.deepEqual(render([null, NaN]), []);
	assert.deepEqual(render([]), []);
});

test('viewport edges use neighboring candle centers for the same blend as the full chart', () => {
	const scores = [1, -1, 0.5];
	assert.deepEqual(render(scores, 1, 1), render(scores));
});
