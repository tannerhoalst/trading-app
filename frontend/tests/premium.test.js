import assert from 'node:assert/strict';
import test from 'node:test';

import {
	formatBasisPoints,
	normalizePremiumBasis,
	robustPremiumScale
} from '../src/lib/utils/premium.js';

test('normalizes signed basis points around a true zero center', () => {
	assert.equal(normalizePremiumBasis(-5, 10), -0.5);
	assert.equal(normalizePremiumBasis(0, 10), 0);
	assert.equal(normalizePremiumBasis(5, 10), 0.5);
	assert.equal(normalizePremiumBasis(20, 10), 1);
	assert.equal(normalizePremiumBasis(-20, 10), -1);
});

test('rejects an unavailable or invalid scale', () => {
	assert.equal(normalizePremiumBasis(null, 5), null);
	assert.equal(normalizePremiumBasis(1, 0), null);
	assert.equal(normalizePremiumBasis(1, null), null);
});

test('uses a robust absolute percentile with an economic floor', () => {
	assert.equal(robustPremiumScale([-1, 1, 2, -2, 100], 80, 1), 2);
	assert.equal(robustPremiumScale([0.1, -0.2], 95, 1), 1);
	assert.equal(robustPremiumScale([], 95, 1), 1);
});

test('formats signed basis points', () => {
	assert.equal(formatBasisPoints(12), '+12.0 bp');
	assert.equal(formatBasisPoints(-2.5), '-2.5 bp');
	assert.equal(formatBasisPoints(0), '0.0 bp');
});
