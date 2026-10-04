import { INDICATOR_PALETTE } from '../shared/indicatorPalette.js';

/** Fixed Bloomberg-inspired candle appearance. */
export function resolveCandleColors(bar) {
	const direction = Number(bar?.close) - Number(bar?.open);
	return {
		body: direction < 0 ? INDICATOR_PALETTE.blue : '#ffffff',
		wick: '#ffffff',
		wickWidth: 1,
		hollow: direction > 0,
		state: direction > 0 ? 'neutral_up' : direction < 0 ? 'neutral_down' : 'neutral_flat'
	};
}
