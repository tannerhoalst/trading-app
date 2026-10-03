import assert from 'node:assert/strict';
import test from 'node:test';

import { formatGroupedInteger } from '../src/lib/shared/numberFormat.js';

test('groups rounded integers every three digits', () => {
	assert.equal(formatGroupedInteger(999), '999');
	assert.equal(formatGroupedInteger(1_000), '1,000');
	assert.equal(formatGroupedInteger(12_345_678.4), '12,345,678');
	assert.equal(formatGroupedInteger(-1_234.6), '-1,235');
});

test('renders non-finite values as zero', () => {
	assert.equal(formatGroupedInteger(Number.NaN), '0');
	assert.equal(formatGroupedInteger(Number.POSITIVE_INFINITY), '0');
});
