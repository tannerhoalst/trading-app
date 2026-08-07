export const TRADING_SESSION_COLORS = Object.freeze({
	asia: '#dc2626',
	london: '#2563eb',
	newYork: '#16a34a',
	asiaLondonOverlap: '#9333ea',
	londonNewYorkOverlap: '#0891b2',
	offSession: '#ffffff'
});

/**
 * Return the display color for a UTC hour in the dashboard's market-session model.
 */
export function getTradingSessionColorForUtcHour(hour) {
	if (!Number.isInteger(hour) || hour < 0 || hour > 23) {
		throw new RangeError(`Invalid UTC hour: ${hour}`);
	}

	const inAsia = hour >= 0 && hour < 9;
	const inLondon = hour >= 8 && hour < 17;
	const inNewYork = hour >= 13 && hour < 22;

	if (inAsia && inLondon) return TRADING_SESSION_COLORS.asiaLondonOverlap;
	if (inLondon && inNewYork) return TRADING_SESSION_COLORS.londonNewYorkOverlap;
	if (inAsia) return TRADING_SESSION_COLORS.asia;
	if (inLondon) return TRADING_SESSION_COLORS.london;
	if (inNewYork) return TRADING_SESSION_COLORS.newYork;
	return TRADING_SESSION_COLORS.offSession;
}

/**
 * Return the market-session color for a candle's Unix timestamp in milliseconds.
 */
export function getTradingSessionColor(timestampMs) {
	const date = new Date(timestampMs);
	if (Number.isNaN(date.getTime())) {
		throw new TypeError(`Invalid candle timestamp: ${timestampMs}`);
	}
	return getTradingSessionColorForUtcHour(date.getUTCHours());
}
