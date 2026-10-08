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
					this.stops.push({ x: left + offset * (right - left), color });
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
	assert.deepEqual(render([0.5, 1]), [
		{
			x: 0,
			y: 50,
			width: 40,
			height: 100,
			stops: [
				{ x: 0, color: 'rgb(127.5, 25.5, 25.5)' },
				{ x: 10, color: 'rgb(127.5, 25.5, 25.5)' },
				{ x: 30, color: 'rgb(255, 51, 51)' },
				{ x: 40, color: 'rgb(255, 51, 51)' }
			]
		}
	]);
});

test('unequal red/blue scores cross black at the interpolated zero rather than the midpoint', () => {
	const stops = render([0.25, -0.75])[0].stops;
	assert.deepEqual(stops, [
		{ x: 0, color: 'rgb(63.75, 12.75, 12.75)' },
		{ x: 10, color: 'rgb(63.75, 12.75, 12.75)' },
		{ x: 15, color: 'rgb(0, 0, 0)' },
		{ x: 30, color: 'rgb(0, 76.5, 191.25)' },
		{ x: 40, color: 'rgb(0, 76.5, 191.25)' }
	]);
	assert.deepEqual(render([-0.25, 0.75])[0].stops[2], { x: 15, color: 'rgb(0, 0, 0)' });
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
	assert.deepEqual(fills[1].stops.at(-2), { x: 70, color: 'rgb(0, 0, 0)' });
	assert.deepEqual(render([null, NaN]), []);
	assert.deepEqual(render([]), []);
});

test('viewport edges use neighboring candle centers for the same blend as the full chart', () => {
	const scores = [1, -1, 0.5];
	assert.deepEqual(render(scores, 1, 1), render(scores));
});
