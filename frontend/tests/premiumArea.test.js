import assert from 'node:assert/strict';
import test from 'node:test';
import { PremiumIndicator } from '../src/lib/chart/renderers/PremiumIndicator.js';
import { renderPremiumArea } from '../src/lib/chart/renderers/PremiumArea.js';

function draw(rates) {
	const indicator = new PremiumIndicator();
	indicator.timeScale = { indexToX: (i) => i * 20 };
	const bars = indicator.visiblePremiumBars({
		data: rates.map((premiumIndex) => ({ premiumIndex }))
	});
	indicator.updateRange(bars.map((bar) => bar.basisPoints));
	const fills = [],
		clips = [],
		gradients = [];
	let path;
	const ctx = {
		save() {},
		restore() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push(['move', x, y]);
		},
		lineTo(x, y) {
			path.push(['line', x, y]);
		},
		closePath() {
			path.push(['close']);
		},
		rect(...args) {
			path.push(['rect', ...args]);
		},
		clip() {
			clips.push(path);
		},
		createLinearGradient(...coordinates) {
			const gradient = {
				coordinates,
				stops: [],
				addColorStop(...stop) {
					this.stops.push(stop);
				}
			};
			gradients.push(gradient);
			return gradient;
		},
		fill() {
			fills.push(path);
		}
	};
	renderPremiumArea(ctx, indicator, 0, 10, 200, 100, bars);
	return { fills, clips, gradients };
}

test('premium fill follows the curve to zero, with opposite colors clipped to each side', () => {
	const { fills, clips, gradients } = draw([0.0001, -0.0001]);
	assert.deepEqual(clips, [
		[['rect', 0, 10, 200, 100]],
		[['rect', 0, 10, 200, 50]],
		[['rect', 0, 60, 200, 50]]
	]);
	assert.deepEqual(fills[0], [
		['move', 0, 60],
		['line', 0, 15],
		['line', 20, 105],
		['line', 20, 60],
		['close']
	]);
	assert.deepEqual(fills[1], fills[0]);
	assert.deepEqual(
		gradients.map(({ coordinates, stops }) => ({
			coordinates,
			stops: stops.filter(([position]) => position === 0 || position === 0.5 || position === 1)
		})),
		[
			{
				coordinates: [0, 60, 0, 15],
				stops: [
					[0, 'rgba(208, 32, 48, 0.5)'],
					[0.5, 'rgba(208, 32, 48, 0.125)'],
					[1, 'rgba(208, 32, 48, 0)']
				]
			},
			{
				coordinates: [0, 60, 0, 105],
				stops: [
					[0, 'rgba(37, 150, 190, 0.5)'],
					[0.5, 'rgba(37, 150, 190, 0.125)'],
					[1, 'rgba(37, 150, 190, 0)']
				]
			}
		]
	);
});

test('unavailable premium breaks the filled region and does not join across missing candles', () => {
	const { fills } = draw([0.0001, 0.0002, null, -0.0001, -0.0002]);
	for (const path of fills) {
		assert.deepEqual(
			path.filter(([command]) => command === 'move').map(([, x]) => x),
			[0, 60]
		);
		assert.equal(path.filter(([command]) => command === 'close').length, 2);
	}
});

test('one-sided premium fills only its own side and zero or empty premium has no area', () => {
	assert.equal(draw([0.0001, 0.0002]).fills.length, 1);
	assert.equal(draw([-0.0001, -0.0002]).fills.length, 1);
	assert.deepEqual(draw([]).fills, []);
	assert.deepEqual(draw([null, null]).fills, []);
	assert.deepEqual(draw([0.0001]).fills, []);
	for (const path of draw([0, 0]).fills) {
		assert.ok(path.filter(([command]) => command !== 'close').every(([, , y]) => y === 60));
	}
});
