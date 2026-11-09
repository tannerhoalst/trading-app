import { openInterestCandle } from "./openInterest.js";
import { TIMEFRAMES } from "./contract.js";
export { TIMEFRAMES, DEFAULT_TIMEFRAME } from "./contract.js";

export function getIntervalStart(timestamp, timeframe) {
	if (!Object.hasOwn(TIMEFRAMES, timeframe))
		throw new Error(`Unsupported timeframe: ${timeframe}`);
	return (
		Math.floor(timestamp / (TIMEFRAMES[timeframe] * 1000)) *
		TIMEFRAMES[timeframe] *
		1000
	);
}

/** Completeness describes expected minute observations, independently of bucket arrival order. */
export function aggregateCandles(
	minuteCandles,
	targetTimeframe,
	cutoffMs = null,
) {
	if (!Object.hasOwn(TIMEFRAMES, targetTimeframe))
		throw new Error("Unsupported timeframe");
	if (!Array.isArray(minuteCandles) || !minuteCandles.length) return [];
	const duration = TIMEFRAMES[targetTimeframe] * 1000,
		expected = duration / 60000;
	const grouped = new Map();
	let previous = -Infinity;
	for (const candle of minuteCandles) {
		if (
			!Number.isSafeInteger(candle.time) ||
			candle.time % 60000 ||
			candle.time <= previous
		)
			throw new Error("Minutes must be unique and ordered");
		previous = candle.time;
		const time = getIntervalStart(candle.time, targetTimeframe);
		let state = grouped.get(time);
		const oi = openInterestCandle(candle);
		if (!state) {
			state = {
				bar: {
					...candle,
					time,
					openInterestOhlc: oi,
					openInterest: oi?.close ?? null,
				},
				count: 0,
				last: candle.time - 60000,
				continuous: candle.time === time,
				oiComplete: true,
				fundingComplete: true,
			};
			delete state.bar.perpCvd;
			delete state.bar.spotCvd;
			state.bar.perpDelta ??= null;
			state.bar.spotDelta ??= null;
			grouped.set(time, state);
		} else {
			const bar = state.bar;
			bar.high = Math.max(bar.high, candle.high);
			bar.low = Math.min(bar.low, candle.low);
			bar.close = candle.close;
			bar.volume = (bar.volume || 0) + (candle.volume || 0);
			for (const field of ["perpDelta", "spotDelta", "tradeCount"])
				if (Number.isFinite(candle[field]))
					bar[field] = (bar[field] ?? 0) + candle[field];
			for (const field of ["perpVolume", "spotVolume"])
				bar[field] =
					Number.isFinite(bar[field]) &&
					Number.isFinite(candle[field]) &&
					candle.time === state.last + 60000
						? bar[field] + candle[field]
						: null;
			bar.deltaComplete &&= candle.deltaComplete === true;
			bar.tradeCoverageMask =
				(bar.tradeCoverageMask ?? 0) & (candle.tradeCoverageMask ?? 0);
			bar.deltaFinalized &&= candle.deltaFinalized === true;
			bar.deltaEndTime = candle.deltaEndTime;
			if (oi) {
				const before = bar.openInterestOhlc;
				bar.openInterestOhlc = before
					? {
							open: before.open,
							high: Math.max(before.high, oi.high),
							low: Math.min(before.low, oi.low),
							close: oi.close,
							coverage_complete: true,
						}
					: oi;
			}
			bar.openInterest = oi?.close ?? null;
			bar.fundingRate = candle.fundingRate ?? null;
			bar.fundingVenues = candle.fundingVenues ?? 0;
		}
		state.count++;
		state.continuous &&= candle.time === state.last + 60000;
		state.last = candle.time;
		state.oiComplete &&= oi !== null;
		state.fundingComplete &&=
			Number.isFinite(candle.fundingRate) && candle.fundingVenues === 15;
	}
	const latest = Math.max(...grouped.keys());
	return [...grouped.values()].map((state) => {
		const bar = state.bar;
		const complete =
			state.count === expected &&
			state.continuous &&
			state.last === bar.time + duration - 60000;
		const closed =
			cutoffMs === null ? bar.time < latest : bar.time + duration <= cutoffMs;
		bar.coverage = {
			expectedMinutes: expected,
			observedMinutes: state.count,
			priceComplete: complete,
			openInterestComplete: complete && state.oiComplete,
			fundingComplete: complete && state.fundingComplete,
		};
		bar.closed = closed;
		bar.bandInputPartial =
			!!bar.bandInputPartial || !state.continuous || (closed && !complete);
		bar.deltaComplete = bar.deltaComplete === true && complete;
		if (!state.continuous || (closed && !complete)) {
			bar.perpVolume = null;
			bar.spotVolume = null;
		}
		if (bar.openInterestOhlc)
			bar.openInterestOhlc = {
				...bar.openInterestOhlc,
				coverage_complete:
					state.oiComplete && state.continuous && (complete || !closed),
			};
		return bar;
	});
}
