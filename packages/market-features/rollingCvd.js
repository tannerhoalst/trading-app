import { FULL_TRADE_MASK } from "./contract.js";
import { rollingDistribution } from "./rollingDistribution.js";
export const CVD_WINDOW_BARS = 1440;
export { TRADE_DELTA_FIELDS } from "./contract.js";

export function tradeDeltaToBar(delta, time) {
	if (delta?.universe_mask !== FULL_TRADE_MASK) delta = null;
	const available =
		Number.isFinite(delta?.perp) && Number.isFinite(delta?.spot);
	return {
		tradeCount:
			Number.isSafeInteger(delta?.trade_count) && delta.trade_count >= 0
				? delta.trade_count
				: null,
		perpDelta: available ? delta.perp : null,
		spotDelta: available ? delta.spot : null,
		perpVolume:
			Number.isFinite(delta?.perp_volume) &&
			delta.perp_volume >= Math.abs(delta.perp)
				? delta.perp_volume
				: null,
		spotVolume:
			Number.isFinite(delta?.spot_volume) &&
			delta.spot_volume >= Math.abs(delta.spot)
				? delta.spot_volume
				: null,
		deltaComplete:
			available &&
			delta.complete === true &&
			delta.finalized === true &&
			delta.coverage_mask === FULL_TRADE_MASK,
		tradeCoverageMask:
			Number.isInteger(delta?.coverage_mask) &&
			delta.coverage_mask >= 0 &&
			delta.coverage_mask <= FULL_TRADE_MASK
				? delta.coverage_mask
				: 0,
		deltaFinalized: delta?.finalized === true,
		deltaEndTime: time + 60_000,
	};
}

/**
 * Cumulative perp-minus-spot delta, centered on its trailing 1,440-candle mean.
 * The display score is the population z-score, without range normalization.
 * Brightness uses a quiet +/-1 region and a gradual, symmetric saturation curve.
 * Aggregate timeframes first. Each candle uses only its own trailing history;
 * missing pairs stay unavailable and partial history is usable immediately.
 */
export function rollingCvd(bars, windowBars = CVD_WINDOW_BARS) {
	const update = cvdSeries(windowBars);
	return bars.map((_, index) => update(bars, index));
}

export function cvdSeries(windowBars = CVD_WINDOW_BARS, revisable = false) {
	if (!Number.isInteger(windowBars) || windowBars < 2)
		throw new Error("CVD lookback must be an integer of at least two candles");
	let spotCvd = 0;
	let perpCvd = 0;
	const observe = rollingDistribution(windowBars, revisable);
	let incompleteCount = 0;
	const prefix = [];
	let next = 0;
	return (bars, index) => {
		if (index !== next) {
			[spotCvd, perpCvd, incompleteCount] = index ? prefix[index - 1] : [0, 0, 0];
		}
		next = index + 1;
		const bar = bars[index];
		const available =
			Number.isFinite(bar.spotDelta) && Number.isFinite(bar.perpDelta);
		if (available) {
			spotCvd += bar.spotDelta;
			perpCvd += bar.perpDelta;
			if (bar.deltaComplete !== true) incompleteCount++;
		}
		const expired = bars[index - windowBars];
		if (
			Number.isFinite(expired?.spotDelta) &&
			Number.isFinite(expired?.perpDelta) &&
			expired.deltaComplete !== true
		)
			incompleteCount--;
		const difference = available ? perpCvd - spotCvd : null;
		if (revisable) prefix[index] = [spotCvd, perpCvd, incompleteCount];
		const stats = observe(difference, index);
		return {
			time: bar.time,
			spotCvd,
			perpCvd,
			difference,
			minD: stats.min,
			maxD: stats.max,
			meanD: stats.average,
			stdD: stats.std,
			zScore: stats.zScore,
			score: stats.zScore,
			previousMinD: stats.previousMin,
			previousMaxD: stats.previousMax,
			windowCount: Math.min(index + 1, windowBars),
			sampleCount: stats.sampleCount,
			partial: stats.sampleCount < windowBars || incompleteCount > 0,
		};
	};
}
