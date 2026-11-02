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

/** Keep ordinary deviations quiet; approach 50% opacity without a hard z-score cap. */
export function imbalanceOpacity(score) {
	if (!Number.isFinite(score)) return 0;
	const strength = Math.max(0, Math.abs(score) - 1);
	return CVD_BACKGROUND_STYLE.maxOpacity * (strength / (1 + strength));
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
 * Cumulative perp-minus-spot delta, centered on its trailing 1,440-candle mean.
 * The display score is the population z-score, without range normalization.
 * Brightness uses a quiet +/-1 region and a gradual, symmetric saturation curve.
 * Aggregate timeframes first. Each candle uses only its own trailing history;
 * missing pairs stay unavailable and partial history is usable immediately.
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
	let mean = 0;
	let m2 = 0;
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
		let rebuildMoments = index % windowBars === 0;
		if (cutoff >= 0 && raw[cutoff] !== null) {
			const oldM2 = m2;
			const distance = raw[cutoff] - mean;
			sampleCount--;
			if (sampleCount) {
				mean -= distance / sampleCount;
				m2 -= distance * (raw[cutoff] - mean);
				// Rebase after an extreme expires rather than keeping cancellation noise.
				rebuildMoments ||= oldM2 > 0 && m2 <= oldM2 * 1e-10;
			} else {
				mean = 0;
				m2 = 0;
			}
			if (bars[cutoff].deltaComplete !== true) incompleteCount--;
		}
		if (available) {
			sampleCount++;
			const distance = difference - mean;
			mean += distance / sampleCount;
			m2 += distance * (difference - mean);
			if (bar.deltaComplete !== true) incompleteCount++;
		}
		if (rebuildMoments) {
			mean = 0;
			m2 = 0;
			let count = 0;
			for (let j = Math.max(0, cutoff + 1); j <= index; j++) {
				if (raw[j] === null) continue;
				const distance = raw[j] - mean;
				mean += distance / ++count;
				m2 += distance * (raw[j] - mean);
			}
		}
		// Expire window observations, never the cumulative sums.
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
		if (sampleCount && minD === maxD) {
			mean = minD;
			m2 = 0;
		}
		const meanD = sampleCount ? mean : null;
		const stdD = sampleCount ? Math.sqrt(Math.max(0, m2) / sampleCount) : null;
		const zScore = !available ? null : stdD > 0 ? (difference - mean) / stdD : 0;
		results.push({
			time: bar.time,
			spotCvd,
			perpCvd,
			difference,
			minD,
			maxD,
			meanD,
			stdD,
			zScore,
			score: zScore,
			previousMinD,
			previousMaxD,
			windowCount: Math.min(index + 1, windowBars),
			sampleCount,
			partial: sampleCount < windowBars || incompleteCount > 0
		});
	}
	return results;
}
