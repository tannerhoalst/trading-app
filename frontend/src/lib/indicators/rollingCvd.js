import { INDICATOR_PALETTE, indicatorColorWithOpacity } from '../shared/indicatorPalette.js';

export const CVD_WINDOW_MS = 5 * 24 * 60 * 60 * 1000;
export const TRADE_DELTA_FIELDS = [
	'perpDelta',
	'spotDelta',
	'deltaComplete',
	'deltaEndTime',
	'tradeCount'
];

export function tradeDeltaToBar(delta, time) {
	const available = Number.isFinite(delta?.perp) && Number.isFinite(delta?.spot);
	return {
		tradeCount:
			Number.isSafeInteger(delta?.trade_count) && delta.trade_count >= 0 ? delta.trade_count : null,
		perpDelta: available ? delta.perp : null,
		spotDelta: available ? delta.spot : null,
		deltaComplete: available && delta.complete === true,
		deltaEndTime: time + 60_000
	};
}

export function imbalanceColor(score) {
	if (!Number.isFinite(score) || score === 0) return 'rgba(0, 0, 0, 0)';
	const opacity = Math.min(1, Math.abs(score));
	return indicatorColorWithOpacity(
		score > 0 ? INDICATOR_PALETTE.red : INDICATOR_PALETTE.blue,
		opacity
	);
}

/**
 * PDF p. 4: normalize cumulative perp CVD minus spot CVD against its own
 * trailing five-day extrema (1,440 bars on the document's five-minute chart).
 * The elapsed-time window stays five days on other chart timeframes too.
 * Only observed candle values enter the range; no synthetic zero is inserted.
 * Sorted, unique candles use absolute deltas, so live replacements are idempotent.
 * Missing observations stay unavailable; partial history is usable immediately.
 */
export function rollingCvd(bars) {
	let spotCvd = 0;
	let perpCvd = 0;
	const raw = [];
	const minimum = [];
	const maximum = [];
	let minHead = 0;
	let maxHead = 0;
	const results = [];
	for (let index = 0; index < bars.length; index++) {
		const bar = bars[index];
		const available = Number.isFinite(bar.spotDelta) && Number.isFinite(bar.perpDelta);
		if (available) {
			spotCvd += bar.spotDelta;
			perpCvd += bar.perpDelta;
		}
		const difference = available ? perpCvd - spotCvd : null;
		raw.push(difference);
		const cutoff = bar.time - CVD_WINDOW_MS;
		// Expire extrema, not the cumulative sums. Their arbitrary starting offset
		// cancels from (raw - min) / (max - min).
		while (minHead < minimum.length && bars[minimum[minHead]].time <= cutoff) minHead++;
		while (maxHead < maximum.length && bars[maximum[maxHead]].time <= cutoff) maxHead++;
		if (available) {
			while (minimum.length > minHead && raw[minimum.at(-1)] >= difference) minimum.pop();
			while (maximum.length > maxHead && raw[maximum.at(-1)] <= difference) maximum.pop();
			minimum.push(index);
			maximum.push(index);
		}
		const minD = minHead < minimum.length ? raw[minimum[minHead]] : null;
		const maxD = maxHead < maximum.length ? raw[maximum[maxHead]] : null;
		const score = !available
			? null
			: maxD === minD
				? 0
				: Math.max(-1, Math.min(1, (2 * (difference - minD)) / (maxD - minD) - 1));
		results.push({ time: bar.time, spotCvd, perpCvd, difference, minD, maxD, score });
	}
	return results;
}
