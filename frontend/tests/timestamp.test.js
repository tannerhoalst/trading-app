import assert from 'node:assert/strict';
import test from 'node:test';

import { toEpochMilliseconds } from '../src/lib/shared/timestamp.js';

test('converts epoch seconds to milliseconds', () => {
	assert.equal(toEpochMilliseconds(1_722_816_000), 1_722_816_000_000);
});

test('preserves epoch milliseconds', () => {
	assert.equal(toEpochMilliseconds(1_722_816_000_000), 1_722_816_000_000);
});

test('rejects invalid timestamps', () => {
	assert.throws(() => toEpochMilliseconds('not-a-timestamp'), TypeError);
});
