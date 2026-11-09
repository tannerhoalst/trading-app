function isFinitePositive(value) {
	return Number.isFinite(value) && value > 0;
}

/** Candle midpoint (HL2), not a bid/ask midpoint or the close. */
function candleMidPrice(bar) {
	const high = Number(bar?.high);
	const low = Number(bar?.low);
	return isFinitePositive(high) && isFinitePositive(low) && high >= low
		? (high + low) / 2
		: null;
}

/** Red weights the midpoint of the candle's upper half by volume. */
export function redPriceSource(bar) {
	const mid = candleMidPrice(bar);
	return mid === null ? null : (Number(bar.high) + mid) / 2;
}

/** Cyan weights the midpoint of the candle's lower half by volume. */
export function tealPriceSource(bar) {
	const mid = candleMidPrice(bar);
	return mid === null ? null : (mid + Number(bar.low)) / 2;
}
