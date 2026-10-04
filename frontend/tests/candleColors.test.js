import test from 'node:test';
import assert from 'node:assert/strict';
import { resolveCandleColors } from '../src/lib/indicators/candleColors.js';
import { renderCandles } from '../src/lib/chart/renderers/Candles.js';

test('default candles use hollow white up bodies, filled blue down bodies and white wicks', () => {
	const up = resolveCandleColors({ open: 10, close: 11 });
	const down = resolveCandleColors({ open: 11, close: 10 });
	const flat = resolveCandleColors({ open: 10, close: 10 });
	assert.equal(up.body, '#ffffff');
	assert.equal(up.hollow, true);
	assert.equal(down.body, '#0066ff');
	assert.equal(down.hollow, false);
	assert.equal(flat.body, '#ffffff');
	assert.equal(flat.hollow, false);
	for (const colors of [up, down, flat]) {
		assert.equal(colors.wick, '#ffffff');
		assert.equal(colors.wickWidth, 1);
	}
});

test('default renderer masks hollow interiors, fills down bodies and draws thin white wicks and dojis', () => {
	const bars = [
		{ open: 10, close: 12 },
		{ open: 12, close: 10 },
		{ open: 11, close: 11 }
	].map((bar) => ({ ...bar, high: 14, low: 8, volume: 1 }));
	for (const dpr of [1, 2]) {
		for (const width of [1, 10]) {
			const fills = [];
			const outlines = [];
			const strokes = [];
			const ctx = {
				getTransform: () => ({ a: dpr }),
				beginPath() {},
				moveTo() {},
				lineTo() {},
				fillRect() {
					fills.push(this.fillStyle);
				},
				strokeRect() {
					outlines.push(this.strokeStyle);
				},
				stroke() {
					strokes.push({ color: this.strokeStyle, width: this.lineWidth });
				}
			};
			renderCandles(
				ctx,
				{ data: bars, fromIndex: 0 },
				{ y: 0 },
				{
					width: 100,
					timeScale: { getBarWidth: () => width, indexToX: (i) => 20 + i * 20 },
					priceScale: { priceToY: (price) => 100 - price * 5 }
				}
			);
			assert.deepEqual(fills, ['#000000', '#0066ff']);
			assert.deepEqual(outlines, width > 2 ? ['#ffffff', '#0066ff'] : ['#ffffff']);
			// Three wicks plus the doji's horizontal body; all one physical pixel wide.
			assert.deepEqual(strokes, Array(4).fill({ color: '#ffffff', width: 1 / dpr }));
		}
	}
});
