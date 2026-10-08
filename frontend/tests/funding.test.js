import assert from 'node:assert/strict';
import test from 'node:test';
import {
	FundingIndicator,
	fundingPercentRange
} from '../src/lib/chart/renderers/FundingIndicator.js';

test('funding keeps zero visible and preserves percentage conversion', () => {
	assert.deepEqual(fundingPercentRange([5, 10]), { min: 0, max: 0.1 });
	assert.deepEqual(fundingPercentRange([-10, -5]), { min: -0.1, max: 0 });
	const indicator = new FundingIndicator();
	indicator.updateRange([-25, 100]);
	assert.equal(indicator.getCursorReadout(5, 100).text, '+1.0000%');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-0.2500%');
	assert.equal(indicator.readBasisPoints({ fundingRate: 0.0001 }), 1);
	assert.equal(indicator.colorForValue(0.01), '#00cc00');
	assert.equal(indicator.colorForValue(-0.01), '#ff3333');
	const flat = fundingPercentRange([5, 5]);
	assert.deepEqual(flat, { min: 0, max: 0.05 });
	const zero = fundingPercentRange([0, 0]);
	assert.ok(zero.min < 0 && zero.max > 0);
});

test('funding draws only a line, splits colors exactly at zero, and breaks at missing values', () => {
	const indicator = new FundingIndicator();
	const data = [0.0001, -0.0001, null, 0.0002, 0.0001].map((fundingRate) => ({ fundingRate }));
	indicator.timeScale = { indexToX: (i) => i * 10 };
	const bars = indicator.visibleFundingBars({ data, fromIndex: 0 });
	indicator.updateRange(bars.map((bar) => bar.basisPoints));
	const strokes = [];
	let path;
	const ctx = {
		save() {},
		restore() {},
		rect() {},
		clip() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push([x, y]);
		},
		lineTo(x, y) {
			path.push([x, y]);
		},
		stroke() {
			strokes.push({ color: this.strokeStyle, path });
		},
		fillRect() {
			assert.fail('Funding trace must not fill bars or areas');
		},
		fill() {
			assert.fail('Funding trace must not fill bars or areas');
		}
	};
	indicator.renderFundingLine(ctx, 0, 0, 100, 100, bars);
	assert.equal(strokes.length, 3);
	assert.deepEqual(
		strokes.map((stroke) => stroke.color),
		['#00cc00', '#ff3333', '#00cc00']
	);
	assert.deepEqual(strokes[0].path.at(-1), [5, indicator.percentToPaneY(0, 0, 100)]);
	assert.deepEqual(strokes[1].path[0], strokes[0].path.at(-1));
	assert.deepEqual(
		strokes[2].path.map(([x]) => x),
		[30, 40]
	);
});
