import test from 'node:test';
import assert from 'node:assert/strict';
import {
	CANDLE_COLOR_MODES,
	DEFAULT_CANDLE_COLOR_MODE,
	PRICE_OI_CANDLE_COLORS,
	resolveCandleColors
} from '../src/lib/indicators/candleColors.js';
import { TRADING_SESSION_COLORS } from '../src/lib/shared/tradingSessions.js';
import { renderCandles } from '../src/lib/chart/renderers/Candles.js';

const previous = { openInterest: 100 };

test('default candles use hollow white up bodies, filled blue down bodies and white wicks', () => {
	assert.equal(DEFAULT_CANDLE_COLOR_MODE, CANDLE_COLOR_MODES.NEUTRAL);
	const up = resolveCandleColors({ open: 10, close: 11 });
	const down = resolveCandleColors({ open: 11, close: 10 });
	const flat = resolveCandleColors({ open: 10, close: 10 });
	assert.equal(up.body, '#ffffff');
	assert.equal(up.hollow, true);
	assert.equal(down.body, '#0066ff');
	assert.equal(down.hollow, false);
	assert.equal(flat.body, '#ffffff');
	assert.equal(flat.hollow, false);
	for (const colors of [up, down, flat]) {
		assert.equal(colors.wick, '#ffffff');
		assert.equal(colors.wickWidth, 1);
	}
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

test('default renderer masks hollow interiors, fills down bodies and draws thin white wicks and dojis', () => {
	const bars = [
		{ open: 10, close: 12 },
		{ open: 12, close: 10 },
		{ open: 11, close: 11 }
	].map((bar) => ({ ...bar, high: 14, low: 8, volume: 1 }));
	for (const dpr of [1, 2]) {
		for (const width of [1, 10]) {
			const fills = [];
			const outlines = [];
			const strokes = [];
			const ctx = {
				getTransform: () => ({ a: dpr }),
				beginPath() {},
				moveTo() {},
				lineTo() {},
				fillRect() {
					fills.push(this.fillStyle);
				},
				strokeRect() {
					outlines.push(this.strokeStyle);
				},
				stroke() {
					strokes.push({ color: this.strokeStyle, width: this.lineWidth });
				}
			};
			renderCandles(
				ctx,
				{ data: bars, fromIndex: 0 },
				{ y: 0 },
				{
					width: 100,
					timeScale: { getBarWidth: () => width, indexToX: (i) => 20 + i * 20 },
					priceScale: { priceToY: (price) => 100 - price * 5 },
					dataSeries: { bars },
					candleColorMode: DEFAULT_CANDLE_COLOR_MODE
				}
			);
			assert.deepEqual(fills, ['#000000', '#0066ff']);
			assert.deepEqual(outlines, width > 2 ? ['#ffffff', '#0066ff'] : ['#ffffff']);
			// Three wicks plus the doji's horizontal body; all one physical pixel wide.
			assert.deepEqual(strokes, Array(4).fill({ color: '#ffffff', width: 1 / dpr }));
		}
	}
});
