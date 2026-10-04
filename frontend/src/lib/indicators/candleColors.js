import { getTradingSessionColor } from '../shared/tradingSessions.js';
import { INDICATOR_PALETTE } from '../shared/indicatorPalette.js';

export const CANDLE_COLOR_MODES = Object.freeze({
	NEUTRAL: 'neutral',
	PRICE_OI: 'price_oi',
	TRADING_SESSION: 'trading_session'
});

export const DEFAULT_CANDLE_COLOR_MODE = CANDLE_COLOR_MODES.NEUTRAL;

export const PRICE_OI_CANDLE_COLORS = Object.freeze({
	longBuildup: '#00FF66',
	shortSqueeze: '#005522',
	shortBuildup: '#FF0033',
	longFlush: '#550011'
});

function finiteNumber(value) {
	if (value === null || value === undefined || value === '') return null;
	const number = Number(value);
	return Number.isFinite(number) ? number : null;
}

export function neutralCandleColors(bar) {
	const direction = Number(bar?.close) - Number(bar?.open);
	return {
		body: direction < 0 ? INDICATOR_PALETTE.blue : '#ffffff',
		wick: '#ffffff',
		wickWidth: 1,
		hollow: direction > 0,
		state: direction > 0 ? 'neutral_up' : direction < 0 ? 'neutral_down' : 'neutral_flat'
	};
}

/** Classify a candle from its body direction and closing OI change from the prior chart candle. */
export function resolveCandleColors(bar, previousBar, mode = CANDLE_COLOR_MODES.NEUTRAL) {
	const neutral = neutralCandleColors(bar);
	if (mode === CANDLE_COLOR_MODES.TRADING_SESSION) {
		const time = finiteNumber(bar?.time);
		if (time === null) return neutral;
		const color = getTradingSessionColor(time);
		return { body: color, wick: color, state: 'trading_session' };
	}
	if (mode !== CANDLE_COLOR_MODES.PRICE_OI) return neutral;

	const open = finiteNumber(bar?.open);
	const close = finiteNumber(bar?.close);
	const openInterest = finiteNumber(bar?.openInterest);
	const previousOpenInterest = finiteNumber(previousBar?.openInterest);
	if (open === null || close === null || openInterest === null || previousOpenInterest === null) {
		return neutral;
	}

	const priceDirection = close - open;
	const openInterestChange = openInterest - previousOpenInterest;
	if (priceDirection === 0 || openInterestChange === 0) return neutral;

	let body;
	let state;
	if (priceDirection > 0 && openInterestChange > 0) {
		body = PRICE_OI_CANDLE_COLORS.longBuildup;
		state = 'long_buildup';
	} else if (priceDirection > 0) {
		body = PRICE_OI_CANDLE_COLORS.shortSqueeze;
		state = 'short_squeeze';
	} else if (openInterestChange > 0) {
		body = PRICE_OI_CANDLE_COLORS.shortBuildup;
		state = 'short_buildup';
	} else {
		body = PRICE_OI_CANDLE_COLORS.longFlush;
		state = 'long_flush';
	}

	return { body, wick: body, state };
}
