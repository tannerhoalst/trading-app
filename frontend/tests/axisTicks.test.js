import assert from 'node:assert/strict';
import test from 'node:test';

import { generateInteriorTicks, selectSpacedAxisLabels } from '../src/lib/chart/core/axisTicks.js';

test('price ticks exclude arbitrary visible extrema beside rounded ticks', () => {
	const ticks = generateInteriorTicks(62_533.36, 65_088.06, 8);

	assert.deepEqual(ticks, [63_000, 63_500, 64_000, 64_500, 65_000]);
	assert.equal(ticks.includes(62_533.36), false);
	assert.equal(ticks.includes(65_088.06), false);
});

test('a narrow range still receives one legible interior tick', () => {
	assert.deepEqual(
		generateInteriorTicks(100.001, 100.009, 5),
		[100.002, 100.004, 100.006, 100.008]
	);
});

test('small indicator axes omit edge, crowded, and live-badge labels', () => {
	const labels = selectSpacedAxisLabels(
		[5, 17, 29, 41, 53, 65].map((y) => ({ y, text: String(y) })),
		{
			top: 0,
			bottom: 70,
			edgePadding: 7,
			minSpacing: 14,
			blockedRanges: [{ min: 25, max: 45 }]
		}
	);

	assert.deepEqual(
		labels.map(({ y }) => y),
		[17, 53]
	);
});
