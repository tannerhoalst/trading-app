import { INDICATOR_PALETTE, indicatorColorWithOpacity } from '../shared/indicatorPalette.js';

export const CVD_WINDOW_MS = 14 * 24 * 60 * 60 * 1000;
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
 * One trailing window (time - 14 days, time]. Prefix sums let us rebase each
 * candle's path to zero at its window's start. Min/max queues contain points on
 * that SAME path, including the starting point, never previous rolling sums.
 * Sorted, unique candles use absolute deltas, so replacing a live candle is
 * idempotent. Use all available deltas immediately, even with less than fourteen
 * days of history; unavailable observations contribute nothing to the path.
 */
export function rollingCvd(bars) {
	let left = 0;
	let spotRolling = 0;
	let perpRolling = 0;
	const prefix = [0];
	const minimum = [0];
	const maximum = [0];
	let minHead = 0;
	let maxHead = 0;
	const results = [];
	for (let index = 0; index < bars.length; index++) {
		const bar = bars[index];
		const available = Number.isFinite(bar.spotDelta) && Number.isFinite(bar.perpDelta);
		if (available) {
			spotRolling += bar.spotDelta;
			perpRolling += bar.perpDelta;
		}
		const point = index + 1;
		prefix.push(prefix[index] + (available ? bar.perpDelta - bar.spotDelta : 0));
		const cutoff = bar.time - CVD_WINDOW_MS;
		while (left <= index && bars[left].time <= cutoff) {
			const expired = bars[left++];
			if (Number.isFinite(expired.spotDelta) && Number.isFinite(expired.perpDelta)) {
				spotRolling -= expired.spotDelta;
				perpRolling -= expired.perpDelta;
			}
		}
		// Keep prefix[left]: it is the zero at the start of the current path.
		while (minHead < minimum.length && minimum[minHead] < left) minHead++;
		while (maxHead < maximum.length && maximum[maxHead] < left) maxHead++;
		while (minimum.length > minHead && prefix[minimum.at(-1)] >= prefix[point]) minimum.pop();
		while (maximum.length > maxHead && prefix[maximum.at(-1)] <= prefix[point]) maximum.pop();
		minimum.push(point);
		maximum.push(point);
		const difference = available ? prefix[point] - prefix[left] : null;
		const minD = prefix[minimum[minHead]] - prefix[left];
		const maxD = prefix[maximum[maxHead]] - prefix[left];
		const score = !available
			? null
			: maxD === minD
				? 0
				: Math.max(-1, Math.min(1, (2 * (difference - minD)) / (maxD - minD) - 1));
		results.push({
			time: bar.time,
			spotRolling,
			perpRolling,
			difference,
			minD,
			maxD,
			score
		});
	}
	return results;
}
