import assert from 'node:assert/strict';
import test from 'node:test';

import {
	calculateImbalanceRegimeStrength,
	getImbalanceRegimeFill
} from '../src/lib/utils/imbalanceRegime.js';

test('ordinary imbalance remains fully transparent inside the neutral zone', () => {
	assert.equal(calculateImbalanceRegimeStrength(0), 0);
	assert.equal(calculateImbalanceRegimeStrength(0.6), 0);
	assert.deepEqual(getImbalanceRegimeFill(0.4, 10_000), {
		direction: 'neutral',
		strength: 0,
		opacity: 0,
		fillStyle: null
	});
});

test('tail observations are rebased and squared', () => {
	assert.ok(Math.abs(calculateImbalanceRegimeStrength(0.8) - 0.25) < 1e-12);
	assert.equal(calculateImbalanceRegimeStrength(1), 1);
	assert.equal(calculateImbalanceRegimeStrength(-1), 1);
});

test('positive extremes are red and negative extremes are teal at full configured strength', () => {
	assert.equal(getImbalanceRegimeFill(1, 500).fillStyle, 'rgba(220, 38, 38, 0.7800)');
	assert.equal(getImbalanceRegimeFill(-1, -500).fillStyle, 'rgba(13, 148, 136, 0.7800)');
});
