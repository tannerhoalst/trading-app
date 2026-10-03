import assert from 'node:assert/strict';
import test from 'node:test';

import {
	getTradingSessionColor,
	getTradingSessionColorForUtcHour,
	TRADING_SESSION_COLORS
} from '../src/lib/shared/tradingSessions.js';

test('assigns each regional session and overlap on a summer date', () => {
	const summer = Date.UTC(2026, 7, 4);
	assert.equal(getTradingSessionColorForUtcHour(0, summer), TRADING_SESSION_COLORS.asia);
	assert.equal(
		getTradingSessionColorForUtcHour(7, summer),
		TRADING_SESSION_COLORS.asiaLondonOverlap
	);
	assert.equal(getTradingSessionColorForUtcHour(9, summer), TRADING_SESSION_COLORS.london);
	assert.equal(
		getTradingSessionColorForUtcHour(12, summer),
		TRADING_SESSION_COLORS.londonNewYorkOverlap
	);
	assert.equal(getTradingSessionColorForUtcHour(16, summer), TRADING_SESSION_COLORS.newYork);
	assert.equal(getTradingSessionColorForUtcHour(21, summer), TRADING_SESSION_COLORS.offSession);
});

test('moves London and New York UTC boundaries with daylight saving time', () => {
	const winter = Date.UTC(2026, 0, 5);
	const summer = Date.UTC(2026, 7, 4);

	assert.equal(getTradingSessionColorForUtcHour(7, winter), TRADING_SESSION_COLORS.asia);
	assert.equal(
		getTradingSessionColorForUtcHour(8, winter),
		TRADING_SESSION_COLORS.asiaLondonOverlap
	);
	assert.equal(getTradingSessionColorForUtcHour(12, winter), TRADING_SESSION_COLORS.london);
	assert.equal(
		getTradingSessionColorForUtcHour(13, winter),
		TRADING_SESSION_COLORS.londonNewYorkOverlap
	);
	assert.equal(getTradingSessionColorForUtcHour(21, winter), TRADING_SESSION_COLORS.newYork);
	assert.equal(getTradingSessionColorForUtcHour(22, winter), TRADING_SESSION_COLORS.offSession);

	assert.equal(
		getTradingSessionColorForUtcHour(7, summer),
		TRADING_SESSION_COLORS.asiaLondonOverlap
	);
	assert.equal(
		getTradingSessionColorForUtcHour(12, summer),
		TRADING_SESSION_COLORS.londonNewYorkOverlap
	);
	assert.equal(getTradingSessionColorForUtcHour(20, summer), TRADING_SESSION_COLORS.newYork);
	assert.equal(getTradingSessionColorForUtcHour(21, summer), TRADING_SESSION_COLORS.offSession);
});

test('colors candles from their UTC timestamp', () => {
	assert.equal(
		getTradingSessionColor(Date.UTC(2026, 7, 4, 23, 30)),
		TRADING_SESSION_COLORS.offSession
	);
});

test('rejects invalid session inputs', () => {
	assert.throws(() => getTradingSessionColorForUtcHour(24), RangeError);
	assert.throws(() => getTradingSessionColorForUtcHour(12, 'invalid'), TypeError);
	assert.throws(() => getTradingSessionColor('invalid'), TypeError);
});
