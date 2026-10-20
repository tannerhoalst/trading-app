import { CVD_BACKGROUND_STYLE, indicatorColorWithOpacity } from '../shared/indicatorPalette.js';

export const CVD_WINDOW_BARS = 1440;
export const TRADE_DELTA_FIELDS = [
	'perpDelta',
	'spotDelta',
	'perpVolume',
	'spotVolume',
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
		perpVolume:
			Number.isFinite(delta?.perp_volume) && delta.perp_volume >= Math.abs(delta.perp)
				? delta.perp_volume
				: null,
		spotVolume:
			Number.isFinite(delta?.spot_volume) && delta.spot_volume >= Math.abs(delta.spot)
				? delta.spot_volume
				: null,
		deltaComplete: available && delta.complete === true,
		deltaEndTime: time + 60_000
	};
}

/** A display-only intensity curve: weak scores fade toward the black pane. */
export function imbalanceOpacity(score) {
	if (!Number.isFinite(score)) return 0;
	return (
		CVD_BACKGROUND_STYLE.maxOpacity *
		Math.min(1, Math.abs(score)) ** CVD_BACKGROUND_STYLE.intensityPower
	);
}

export function imbalanceColor(score) {
	const opacity = imbalanceOpacity(score);
	if (opacity === 0) return 'rgba(0, 0, 0, 0)';
	return indicatorColorWithOpacity(
		score > 0 ? CVD_BACKGROUND_STYLE.positiveColor : CVD_BACKGROUND_STYLE.negativeColor,
		opacity
	);
}

/**
 * PDF p. 4: normalize cumulative perp CVD minus spot CVD against its own
 * trailing 1,440-candle extrema, including the current candle. Apply this count
 * after timeframe aggregation, so the elapsed lookback scales with the timeframe.
 * Only observed candle values enter the range; no synthetic zero is inserted.
 * Sorted, unique candles use absolute deltas, so live replacements are idempotent.
 * Missing observations stay unavailable; partial history is usable immediately.
 */
export function rollingCvd(bars, windowBars = CVD_WINDOW_BARS) {
	if (!Number.isInteger(windowBars) || windowBars < 2)
		throw new Error('CVD lookback must be an integer of at least two candles');
	let spotCvd = 0;
	let perpCvd = 0;
	const raw = [];
	const minimum = [];
	const maximum = [];
	let minHead = 0;
	let maxHead = 0;
	let sampleCount = 0;
	let incompleteCount = 0;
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
		const cutoff = index - windowBars;
		if (available) {
			sampleCount++;
			if (bar.deltaComplete !== true) incompleteCount++;
		}
		if (cutoff >= 0 && raw[cutoff] !== null) {
			sampleCount--;
			if (bars[cutoff].deltaComplete !== true) incompleteCount--;
		}
		// Expire extrema, not the cumulative sums. Their arbitrary starting offset
		// cancels from (raw - min) / (max - min).
		while (minHead < minimum.length && minimum[minHead] <= cutoff) minHead++;
		while (maxHead < maximum.length && maximum[maxHead] <= cutoff) maxHead++;
		// Exclude the current candle when testing a fresh breakout of this same window.
		const previousMinD = minHead < minimum.length ? raw[minimum[minHead]] : null;
		const previousMaxD = maxHead < maximum.length ? raw[maximum[maxHead]] : null;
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
		results.push({
			time: bar.time,
			spotCvd,
			perpCvd,
			difference,
			minD,
			maxD,
			score,
			previousMinD,
			previousMaxD,
			windowCount: Math.min(index + 1, windowBars),
			sampleCount,
			partial: sampleCount < windowBars || incompleteCount > 0
		});
	}
	return results;
}
