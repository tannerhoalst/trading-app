import test from 'node:test';
import assert from 'node:assert/strict';
import {
	CANDLE_COLOR_MODES,
	DEFAULT_CANDLE_COLOR_MODE,
	PRICE_OI_CANDLE_COLORS,
	resolveCandleColors
} from '../src/lib/indicators/candleColors.js';
import { TRADING_SESSION_COLORS } from '../src/lib/shared/tradingSessions.js';

const previous = { openInterest: 100 };

test('candles default to the neutral black-and-white palette', () => {
	assert.equal(DEFAULT_CANDLE_COLOR_MODE, CANDLE_COLOR_MODES.NEUTRAL);
});

test('price-by-OI mode maps all four directional states to the requested colors', () => {
	assert.equal(
		resolveCandleColors(
			{ open: 10, close: 11, openInterest: 110 },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).body,
		PRICE_OI_CANDLE_COLORS.longBuildup
	);
	assert.equal(
		resolveCandleColors(
			{ open: 10, close: 11, openInterest: 90 },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).body,
		PRICE_OI_CANDLE_COLORS.shortSqueeze
	);
	assert.equal(
		resolveCandleColors(
			{ open: 11, close: 10, openInterest: 110 },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).body,
		PRICE_OI_CANDLE_COLORS.shortBuildup
	);
	assert.equal(
		resolveCandleColors(
			{ open: 11, close: 10, openInterest: 90 },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).body,
		PRICE_OI_CANDLE_COLORS.longFlush
	);
});

test('flat or unavailable OI keeps the existing neutral candle scheme', () => {
	assert.equal(
		resolveCandleColors(
			{ open: 10, close: 11, openInterest: 100 },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).state,
		'neutral_up'
	);
	assert.equal(
		resolveCandleColors(
			{ open: 11, close: 10, openInterest: null },
			previous,
			CANDLE_COLOR_MODES.PRICE_OI
		).state,
		'neutral_down'
	);
});

test('trading-session mode reuses every header session color for candle bodies and wicks', () => {
	const sessions = [
		[0, TRADING_SESSION_COLORS.asia],
		[8, TRADING_SESSION_COLORS.asiaLondonOverlap],
		[9, TRADING_SESSION_COLORS.london],
		[13, TRADING_SESSION_COLORS.londonNewYorkOverlap],
		[17, TRADING_SESSION_COLORS.newYork],
		[22, TRADING_SESSION_COLORS.offSession]
	];

	for (const [utcHour, expected] of sessions) {
		const colors = resolveCandleColors(
			{ time: Date.UTC(2026, 7, 20, utcHour), open: 10, close: 11 },
			null,
			CANDLE_COLOR_MODES.TRADING_SESSION
		);
		assert.equal(colors.body, expected);
		assert.equal(colors.wick, expected);
	}
});
