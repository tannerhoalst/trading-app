import { HISTORICAL_INDICATOR_FIELDS, DERIVATIVE_FIELDS } from './barFields.js';

/**
 * Merge a late history snapshot with bars and indicator updates already received live.
 * Live OHLC wins, while a missing live indicator falls back to its persisted value.
 * Pending updates are consumed only once their candle exists.
 */
export function mergeHistoricalAndLiveBars(historicalBars, liveBars, pendingIndicators) {
	const barsByTime = new Map(historicalBars.map((bar) => [bar.time, { ...bar }]));
	for (const liveBar of liveBars) {
		const historicalBar = barsByTime.get(liveBar.time);
		if (!historicalBar) {
			barsByTime.set(liveBar.time, { ...liveBar });
			continue;
		}

		const merged = { ...historicalBar, ...liveBar };
		for (const field of HISTORICAL_INDICATOR_FIELDS) {
			if (liveBar[field] === null || liveBar[field] === undefined) {
				merged[field] = historicalBar[field] ?? null;
			}
		}
		for (const field of DERIVATIVE_FIELDS) {
			if (liveBar[field] === undefined) merged[field] = historicalBar[field] ?? null;
		}
		barsByTime.set(liveBar.time, merged);
	}

	for (const [time, indicators] of pendingIndicators) {
		const bar = barsByTime.get(time);
		if (!bar) continue;
		Object.assign(bar, indicators);
		pendingIndicators.delete(time);
	}

	return Array.from(barsByTime.values()).sort((left, right) => left.time - right.time);
}
