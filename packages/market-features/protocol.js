import { FULL_VENUE_MASK, FULL_TRADE_MASK } from "./contract.js";
import { toEpochMilliseconds } from "./timestamp.js";
import { tradeDeltaToBar } from "./rollingCvd.js";
import { openInterestCandle } from "./openInterest.js";
export * from "./wire.js";

export function isMetricAvailable(row, metric) {
	return row?.provenance?.[metric] !== "unavailable";
}

export function fundingMetricsToBar(metrics) {
	const finite = (value) =>
		value !== null &&
		value !== undefined &&
		value !== "" &&
		Number.isFinite(Number(value))
			? Number(value)
			: null;
	const mask = (value, maximum) =>
		Number.isInteger(value) &&
		value >= 0 &&
		(value & maximum) === value &&
		value <= maximum
			? value
			: 0;
	const fundingVenues = mask(metrics?.funding_venues, FULL_VENUE_MASK);
	return {
		fundingRate: fundingVenues ? finite(metrics?.funding_rate) : null,
		fundingVenues,
	};
}

export function historicalRowToBar(row) {
	const candle = validateCandle(row.candle);
	const numberOrNull = (value) => {
		if (value === null || value === undefined || value === "") return null;
		const number = Number(value);
		return Number.isFinite(number) ? number : null;
	};
	const positiveOrNull = (value) => {
		const number = numberOrNull(value);
		return number !== null && number > 0 ? number : null;
	};
	const oi =
		isMetricAvailable(row, "open_interest") &&
		row.open_interest_ohlc?.venue_mask === FULL_VENUE_MASK
			? openInterestCandle({
					openInterest: positiveOrNull(row.open_interest),
					openInterestOhlc: row.open_interest_ohlc,
				})
			: null;
	return {
		perpBandMinute: row.perp_bands ?? null,
		priceVerified:
			(row.provenance?.candle === "futures_kline" &&
				row.candle_checked_at_ms >= row.candle_open_time + 60000) ||
			(["live_stream", "persisted_live"].includes(row.provenance?.candle) &&
				["live_stream", "persisted_live"].includes(row.provenance?.perp_cvd) &&
				row.trade_delta?.universe_mask === FULL_TRADE_MASK &&
				row.trade_delta.finalized === true &&
				(row.trade_delta.coverage_mask & 1) === 1),
		...fundingMetricsToBar(row.funding),
		candleRevision: revision(row.revisions?.candle),
		tradeRevision: revision(row.revisions?.trades),
		...tradeDeltaToBar(row.trade_delta, row.candle_open_time),
		time: row.candle_open_time,
		...candle,
		openInterest: oi?.close ?? null,
		openInterestOhlc: oi,
	};
}

function revision(value) {
	if (value === undefined) return 0;
	if (!Number.isSafeInteger(value) || value < 0)
		throw new Error("Invalid minute revision");
	return value;
}

function finiteNumber(value) {
	if (value === null || value === undefined || value === "") return null;
	const number = Number(value);
	return Number.isFinite(number) ? number : null;
}

export function validateCandle(candle) {
	if (!candle) throw new Error("Missing candle");
	const values = {};
	for (const field of ["open", "high", "low", "close"]) {
		values[field] = finiteNumber(candle[field]);
		if (values[field] === null || values[field] <= 0)
			throw new Error(`Invalid candle ${field}`);
	}
	if (
		values.high < Math.max(values.open, values.close, values.low) ||
		values.low > Math.min(values.open, values.close)
	)
		throw new Error("Invalid candle range");
	values.volume = finiteNumber(candle.volume) ?? 0;
	if (values.volume < 0) throw new Error("Invalid candle volume");
	return values;
}

/** Normalize wire events once, before anything reaches the store or renderers. */
export function liveMessageToPatch(payload) {
	if (!["candle", "funding", "oi", "cvd"].includes(payload.type)) return null;
	const time = toEpochMilliseconds(payload.time);
	if (time % 60_000 !== 0)
		throw new Error("Market candle timestamp must be aligned to a minute");
	if (payload.type === "candle")
		return {
			time,
			...validateCandle(payload),
			candleRevision: revision(payload.revision),
		};
	if (payload.type === "funding")
		return { time, ...fundingMetricsToBar(payload) };
	if (payload.type === "oi") {
		const oi =
			payload.ohlc?.venue_mask !== FULL_VENUE_MASK
				? null
				: openInterestCandle({
						openInterest: finiteNumber(payload.value),
						openInterestOhlc: payload.ohlc,
					});
		return { time, openInterest: oi?.close ?? null, openInterestOhlc: oi };
	}
	if (payload.type === "cvd")
		return {
			time,
			tradeRevision: revision(payload.revision),
			...tradeDeltaToBar(payload.trade_delta, time),
		};

	return null;
}
