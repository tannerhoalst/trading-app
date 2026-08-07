import assert from 'node:assert/strict';
import test from 'node:test';

import { formatBasisPoints } from '../src/lib/utils/premium.js';

test('formats signed basis points', () => {
	assert.equal(formatBasisPoints(12), '+12.0 bp');
	assert.equal(formatBasisPoints(-2.5), '-2.5 bp');
	assert.equal(formatBasisPoints(0), '0.0 bp');
});
