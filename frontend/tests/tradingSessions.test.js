import assert from 'node:assert/strict';
import test from 'node:test';

import {
	getTradingSessionColor,
	getTradingSessionColorForUtcHour,
	TRADING_SESSION_COLORS
} from '../src/lib/utils/tradingSessions.js';

test('assigns each UTC session and overlap its configured color', () => {
	assert.equal(getTradingSessionColorForUtcHour(0), TRADING_SESSION_COLORS.asia);
	assert.equal(getTradingSessionColorForUtcHour(8), TRADING_SESSION_COLORS.asiaLondonOverlap);
	assert.equal(getTradingSessionColorForUtcHour(9), TRADING_SESSION_COLORS.london);
	assert.equal(getTradingSessionColorForUtcHour(13), TRADING_SESSION_COLORS.londonNewYorkOverlap);
	assert.equal(getTradingSessionColorForUtcHour(17), TRADING_SESSION_COLORS.newYork);
	assert.equal(getTradingSessionColorForUtcHour(22), TRADING_SESSION_COLORS.offSession);
});

test('colors candles from their UTC timestamp', () => {
	assert.equal(
		getTradingSessionColor(Date.UTC(2026, 7, 4, 23, 30)),
		TRADING_SESSION_COLORS.offSession
	);
});

test('rejects invalid session inputs', () => {
	assert.throws(() => getTradingSessionColorForUtcHour(24), RangeError);
	assert.throws(() => getTradingSessionColor('invalid'), TypeError);
});
