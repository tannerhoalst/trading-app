/** Only compare totals sampled with complete coverage of the same four venues. */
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
