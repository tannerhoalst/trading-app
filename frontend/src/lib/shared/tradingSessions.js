export const TRADING_SESSION_COLORS = Object.freeze({
	asia: '#dc2626',
	london: '#2563eb',
	newYork: '#16a34a',
	asiaLondonOverlap: '#9333ea',
	londonNewYorkOverlap: '#0891b2',
	offSession: 'transparent'
});

export const REGIONAL_SESSION_TIME_ZONES = Object.freeze({
	london: 'Europe/London',
	newYork: 'America/New_York'
});

const regionalClocks = Object.fromEntries(
	Object.entries(REGIONAL_SESSION_TIME_ZONES).map(([region, timeZone]) => [
		region,
		new Intl.DateTimeFormat('en-GB', {
			timeZone,
			hour: '2-digit',
			hourCycle: 'h23'
		})
	])
);

function localHour(timestamp, region) {
	const hour = Number(
		regionalClocks[region].formatToParts(timestamp).find((part) => part.type === 'hour')?.value
	);
	if (!Number.isInteger(hour)) throw new TypeError(`Unable to resolve ${region} session time`);
	return hour;
}

function isRegionalBusinessHour(hour) {
	return hour >= 8 && hour < 17;
}

/**
 * Return the display color for a UTC hour on the reference UTC calendar date.
 */
export function getTradingSessionColorForUtcHour(hour, referenceTimestampMs = Date.now()) {
	if (!Number.isInteger(hour) || hour < 0 || hour > 23) {
		throw new RangeError(`Invalid UTC hour: ${hour}`);
	}

	const reference = new Date(Number(referenceTimestampMs));
	if (Number.isNaN(reference.getTime())) {
		throw new TypeError(`Invalid reference date: ${referenceTimestampMs}`);
	}
	return getTradingSessionColor(
		Date.UTC(reference.getUTCFullYear(), reference.getUTCMonth(), reference.getUTCDate(), hour)
	);
}

/**
 * Return the regional-session color for a candle's Unix timestamp in milliseconds.
 * Asia remains 00:00–09:00 UTC. Europe and the US use 08:00–17:00 in their local
 * London and New York clocks so their UTC boundaries follow daylight-saving changes.
 */
export function getTradingSessionColor(timestampMs) {
	const date = new Date(Number(timestampMs));
	if (Number.isNaN(date.getTime())) {
		throw new TypeError(`Invalid candle timestamp: ${timestampMs}`);
	}

	const utcHour = date.getUTCHours();
	const inAsia = utcHour >= 0 && utcHour < 9;
	const inLondon = isRegionalBusinessHour(localHour(date, 'london'));
	const inNewYork = isRegionalBusinessHour(localHour(date, 'newYork'));

	if (inAsia && inLondon) return TRADING_SESSION_COLORS.asiaLondonOverlap;
	if (inLondon && inNewYork) return TRADING_SESSION_COLORS.londonNewYorkOverlap;
	if (inAsia) return TRADING_SESSION_COLORS.asia;
	if (inLondon) return TRADING_SESSION_COLORS.london;
	if (inNewYork) return TRADING_SESSION_COLORS.newYork;
	return TRADING_SESSION_COLORS.offSession;
}
