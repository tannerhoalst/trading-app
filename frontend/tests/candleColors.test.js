import test from 'node:test';
import assert from 'node:assert/strict';
import { resolveCandleColors } from '../src/lib/indicators/candleColors.js';
import { renderCandles } from '../src/lib/chart/renderers/Candles.js';

test('candles use filled white up bodies and gray down bodies with matching wicks', () => {
	const up = resolveCandleColors({ open: 10, close: 11 });
	const down = resolveCandleColors({ open: 11, close: 10 });
	const flat = resolveCandleColors({ open: 10, close: 10 });
	assert.equal(up.body, '#ffffff');
	assert.equal(up.hollow, false);
	assert.equal(down.body, '#808080');
	assert.equal(down.hollow, false);
	assert.equal(flat.body, '#ffffff');
	assert.equal(flat.hollow, false);
	for (const colors of [up, down, flat]) {
		assert.equal(colors.wick, colors.body);
		assert.equal(colors.wickWidth, 1);
	}
});

test('renderer fills white and gray bodies and draws matching thin wicks and white dojis', () => {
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
			assert.deepEqual(fills, ['#ffffff', '#808080']);
			assert.deepEqual(outlines, width > 2 ? ['#ffffff', '#808080'] : []);
			// Three wicks plus the doji's horizontal body; all one physical pixel wide.
			assert.deepEqual(
				strokes,
				['#ffffff', '#808080', '#ffffff', '#ffffff'].map((color) => ({ color, width: 1 / dpr }))
			);
		}
	}
});
