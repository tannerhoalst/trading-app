import assert from 'node:assert/strict';
import test from 'node:test';

import {
	basisPointsToPercent,
	formatBasisPoints,
	formatPremiumPercent,
	validatedPremiumBasisPoints
} from '../src/lib/utils/premium.js';

test('formats signed basis points', () => {
	assert.equal(formatBasisPoints(12), '+12.0 bp');
	assert.equal(formatBasisPoints(-2.5), '-2.5 bp');
	assert.equal(formatBasisPoints(0), '0.0 bp');
});

test('rejects incoherent or impossible same-asset premium values', () => {
	assert.equal(validatedPremiumBasisPoints(-5, 79_960, 80_000), -5);
	assert.equal(validatedPremiumBasisPoints(251_800, 79_000, 3_000), null);
	assert.equal(validatedPremiumBasisPoints(10, 80_000, 80_000), null);
});

test('converts basis points to signed percentage points', () => {
	assert.equal(basisPointsToPercent(25), 0.25);
	assert.equal(basisPointsToPercent(-12.5), -0.125);
	assert.equal(formatPremiumPercent(0.25), '+0.250%');
	assert.equal(formatPremiumPercent(-0.125), '-0.125%');
});
