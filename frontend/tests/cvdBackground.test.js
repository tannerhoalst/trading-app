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
	assert.deepEqual(render([2, 3]), [
		{
			x: 0,
			y: 50,
			width: 40,
			height: 100,
			stops: [
				{ x: 0, color: [52, 8, 12] },
				{ x: 10, color: [52, 8, 12] },
				{ x: 30, color: [69.333, 10.667, 16] },
				{ x: 40, color: [69.333, 10.667, 16] }
			]
		}
	]);
});

test('red/cyan transitions preserve the whole neutral interval instead of only a zero crossing', () => {
	assert.deepEqual(render([2, -3])[0].stops, [
		{ x: 0, color: [52, 8, 12] },
		{ x: 10, color: [52, 8, 12] },
		{ x: 14, color: [0, 0, 0] },
		{ x: 22, color: [0, 0, 0] },
		{ x: 30, color: [12.333, 50, 63.333] },
		{ x: 40, color: [12.333, 50, 63.333] }
	]);
	assert.deepEqual(render([-2, 3])[0].stops.slice(2, 4), [
		{ x: 14, color: [0, 0, 0] },
		{ x: 22, color: [0, 0, 0] }
	]);
});

test('neutral centers and same-sign transitions stay black up to the one-sigma threshold', () => {
	for (const stop of render([-1, -0.5, 0, 0.5, 1])[0].stops)
		assert.deepEqual(stop.color, [0, 0, 0]);
	for (const scores of [
		[0, 2],
		[2, 0],
		[0, -2],
		[-2, 0]
	])
		assert.deepEqual(render(scores)[0].stops[2], { x: 20, color: [0, 0, 0] });
	for (const scores of [
		[1, 2],
		[2, 1],
		[-1, -2],
		[-2, -1]
	])
		assert.equal(render(scores)[0].stops.length, 4); // No duplicate threshold stops.
});

test('zero scores are neutral observations; unavailable candles leave their entire slot empty', () => {
	const fills = render([2, null, -2, 0]);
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
	const scores = [2, -3, 0.5];
	assert.deepEqual(render(scores, 1, 1), render(scores));
});
