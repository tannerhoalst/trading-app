import test from 'node:test';
import assert from 'node:assert/strict';
import { OpenInterestProfileRenderer } from '../src/lib/chart/renderers/OpenInterestProfileRenderer.js';

test('OI profile uses uniform green/red opacity regardless of value-area membership', () => {
	const fills = [];
	const context = {
		fillStyle: '',
		save() {},
		beginPath() {},
		rect() {},
		clip() {},
		fillRect() {
			fills.push(this.fillStyle);
		},
		restore() {}
	};
	const renderer = new OpenInterestProfileRenderer();
	renderer.setProfile({
		binSize: 10,
		pointOfControl: null,
		bins: [
			{
				price: 40,
				netOpenInterest: 20,
				openInterestActivity: 20,
				inValueArea: true
			},
			{
				price: 60,
				netOpenInterest: -10,
				openInterestActivity: 10,
				inValueArea: false
			}
		]
	});

	renderer.render(context, { y: 0, height: 100 }, 500, {
		minValue: 0,
		maxValue: 100,
		priceToY: (price) => 100 - price
	});

	assert.deepEqual(fills, ['rgba(34, 197, 94, 0.36)', 'rgba(239, 68, 68, 0.36)']);
});
