import assert from 'node:assert/strict';
import test from 'node:test';

import {
	basisPointsToPercent,
	formatBasisPoints,
	formatPremiumPercent
} from '../src/lib/utils/premium.js';

test('formats signed basis points', () => {
	assert.equal(formatBasisPoints(12), '+12.0 bp');
	assert.equal(formatBasisPoints(-2.5), '-2.5 bp');
	assert.equal(formatBasisPoints(0), '0.0 bp');
});

test('converts basis points to signed percentage points', () => {
	assert.equal(basisPointsToPercent(25), 0.25);
	assert.equal(basisPointsToPercent(-12.5), -0.125);
	assert.equal(formatPremiumPercent(0.25), '+0.250%');
	assert.equal(formatPremiumPercent(-0.125), '-0.125%');
});
