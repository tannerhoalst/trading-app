import assert from 'node:assert/strict';
import test from 'node:test';
import {
	PremiumIndicator,
	premiumPercentRange
} from '../src/lib/trading-charts/indicators/PremiumIndicator.js';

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

test('premium fits positive-only and negative-only visible ranges without forcing zero', () => {
	assert.deepEqual(premiumPercentRange([5, 10]), { min: 0.05, max: 0.1 });
	assert.deepEqual(premiumPercentRange([-10, -5]), { min: -0.1, max: -0.05 });
	const indicator = new PremiumIndicator();
	indicator.updateRange([5, 10]);
	assert.equal(indicator.percentToPaneY(0.1, 0, 100), 5);
	assert.equal(indicator.percentToPaneY(0.05, 0, 100), 95);
	assert.ok(!indicator.axisValues().includes(0));
	const flat = premiumPercentRange([5, 5]);
	assert.ok(flat.min < 0.05 && flat.max > 0.05 && flat.min > 0);
});
