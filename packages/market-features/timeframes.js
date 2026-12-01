import { PERP_INDICES, FULL_VENUE_MASK, TIMEFRAMES } from "./contract.js";
import { openInterestCandle } from "./openInterest.js";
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

// A timeframe high/low is an extreme within each venue. Combining minute-level
// composite highs first would give a different result when venue peaks do not coincide.
function addPerpMinute(state, minute) {
	const certified = minute?.certified ?? 0;
	state.bandCertified &&= (certified & FULL_VENUE_MASK) === FULL_VENUE_MASK;
	for (const i of PERP_INDICES) {
		const source = minute?.venues?.[i];
		if (!source) {
			if (!(certified & (1 << i))) state.bandAvailable = false;
			continue;
		}
		const { high, low, close, volume } = source;
		if (
			![high, low, close, volume].every(Number.isFinite) ||
			low <= 0 ||
			low > close ||
			high < close ||
			volume <= 0
		) {
			state.bandAvailable = false;
			continue;
		}
		const prior = state.venueBands[i];
		if (prior) {
			prior.high = Math.max(prior.high, high);
			prior.low = Math.min(prior.low, low);
			prior.close = close;
			prior.volume += volume;
		} else state.venueBands[i] = { high, low, close, volume };
	}
}

function compositePerpCandle(state) {
	if (!state.bandAvailable) return null;
	let high = 0,
		low = 0,
		close = 0,
		volume = 0;
	for (const venue of state.venueBands) {
		if (!venue) continue;
		high += venue.high * venue.volume;
		low += venue.low * venue.volume;
		close += venue.close * venue.volume;
		volume += venue.volume;
	}
	return volume > 0
		? { high: high / volume, low: low / volume, close: close / volume, volume }
		: null;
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
				venueBands: [],
				bandCertified: true,
				bandAvailable: true,
			};
			delete state.bar.perpBandMinute;
			delete state.bar.perpCvd;
			delete state.bar.spotCvd;
			state.bar.perpDelta ??= null;
			state.bar.spotDelta ??= null;
			grouped.set(time, state);
		} else {
			const bar = state.bar;
			bar.priceVerified &&= candle.priceVerified === true;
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
		addPerpMinute(state, candle.perpBandMinute);
		state.count++;
		state.continuous &&= candle.time === state.last + 60000;
		state.last = candle.time;
		state.oiComplete &&= oi !== null;
		state.fundingComplete &&=
			Number.isFinite(candle.fundingRate) &&
			candle.fundingVenues === FULL_VENUE_MASK;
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
		if (closed && state.last !== bar.time + duration - 60000)
			bar.openInterest = null;
		bar.bandInput =
			state.continuous && (!closed || (complete && state.bandCertified))
				? compositePerpCandle(state)
				: null;
		bar.bandInputPartial =
			!state.bandCertified ||
			!!bar.bandInputPartial ||
			!state.continuous ||
			(closed && !complete);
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
