import assert from 'node:assert/strict';
import test from 'node:test';

import {
	calculateImbalanceRegimeStrength,
	getImbalanceRegimeFill
} from '../src/lib/utils/imbalanceRegime.js';

test('ordinary pressure remains visible but close to black', () => {
	assert.equal(calculateImbalanceRegimeStrength(0), 0);
	assert.ok(Math.abs(calculateImbalanceRegimeStrength(0.1) - 0.01) < 1e-12);
	assert.ok(Math.abs(calculateImbalanceRegimeStrength(0.6) - 0.36) < 1e-12);
	assert.equal(getImbalanceRegimeFill(0.1, 0.1).fillStyle, 'rgba(220, 38, 38, 0.0078)');
});

test('flow strength uses a selective continuous convex curve', () => {
	assert.ok(Math.abs(calculateImbalanceRegimeStrength(0.8) - 0.64) < 1e-12);
	assert.equal(calculateImbalanceRegimeStrength(1), 1);
	assert.equal(calculateImbalanceRegimeStrength(-1), 1);
	assert.equal(calculateImbalanceRegimeStrength(2), 1);
	assert.equal(calculateImbalanceRegimeStrength(0.5, { exponent: 3 }), 0.125);
});

test('positive extremes are red and negative extremes are blue at full configured strength', () => {
	assert.equal(getImbalanceRegimeFill(1, 500).fillStyle, 'rgba(220, 38, 38, 0.7800)');
	assert.equal(getImbalanceRegimeFill(-1, -500).fillStyle, 'rgba(37, 99, 235, 0.7800)');
});

test('relative position controls hue even when the additive raw state has the opposite sign', () => {
	assert.equal(getImbalanceRegimeFill(-0.5, 12).direction, 'spot-dominant');
	assert.equal(getImbalanceRegimeFill(0.5, -12).direction, 'perp-dominant');
});
