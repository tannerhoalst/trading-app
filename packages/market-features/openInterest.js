/** Only compare totals sampled with complete coverage of the same five perpetual venues. */
export function openInterestCandle(bar) {
	const close = bar?.openInterest;
	if (!Number.isFinite(close) || close <= 0) return null;
	const candle = bar.openInterestOhlc;
	if (
		candle?.coverage_complete === true &&
		["open", "high", "low", "close"].every(
			(key) => Number.isFinite(candle[key]) && candle[key] > 0,
		) &&
		candle.close === close &&
		candle.low <= Math.min(candle.open, close) &&
		candle.high >= Math.max(candle.open, close)
	)
		return { ...candle };
	return null;
}

/** Timeframe aggregation sets openInterest only from a verified closing minute. */
export function openInterestClose(bar) {
	const close = bar?.openInterest;
	const candle = bar?.openInterestOhlc;
	if (!Number.isFinite(close) || close <= 0 || close !== candle?.close)
		return null;
	return typeof candle.coverage_complete === "boolean" ? close : null;
}
