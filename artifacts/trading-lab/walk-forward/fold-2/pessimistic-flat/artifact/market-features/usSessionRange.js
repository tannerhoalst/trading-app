export const US_SESSION_TIME_ZONE = "America/New_York";
export const US_SESSION_OPEN_MINUTE = 9 * 60 + 30;
export const US_SESSION_CLOSE_MINUTE = 16 * 60;

const newYorkClock = new Intl.DateTimeFormat("en-US", {
	timeZone: US_SESSION_TIME_ZONE,
	weekday: "short",
	year: "numeric",
	month: "2-digit",
	day: "2-digit",
	hour: "2-digit",
	minute: "2-digit",
	hourCycle: "h23",
});

function newYorkParts(timestampMs) {
	const timestamp = Number(timestampMs);
	if (!Number.isFinite(timestamp)) return null;

	const date = new Date(timestamp);
	if (Number.isNaN(date.getTime())) return null;

	const parts = Object.fromEntries(
		newYorkClock
			.formatToParts(date)
			.filter((part) => part.type !== "literal")
			.map((part) => [part.type, part.value]),
	);
	const hour = Number(parts.hour);
	const minute = Number(parts.minute);
	if (!Number.isInteger(hour) || !Number.isInteger(minute)) return null;

	return {
		weekday: parts.weekday,
		dateKey: `${parts.year}-${parts.month}-${parts.day}`,
		minuteOfDay: hour * 60 + minute,
	};
}

/**
 * Return the New York cash-session date for a candle-open timestamp.
 * The close boundary is exclusive: a 16:00 ET candle belongs to the after-hours period.
 */
export function getUsSessionKey(timestampMs) {
	const parts = newYorkParts(timestampMs);
	if (!parts || parts.weekday === "Sat" || parts.weekday === "Sun") return null;
	if (
		parts.minuteOfDay < US_SESSION_OPEN_MINUTE ||
		parts.minuteOfDay >= US_SESSION_CLOSE_MINUTE
	) {
		return null;
	}
	return parts.dateKey;
}

function isUsableCandle(bar) {
	if (!bar || bar.isPlaceholder) return false;
	const open = Number(bar.open);
	const high = Number(bar.high);
	const low = Number(bar.low);
	const close = Number(bar.close);
	const volume = Number(bar.volume);
	if (![open, high, low, close].every(Number.isFinite) || high < low)
		return false;

	// Historical continuity placeholders are flat, zero-volume candles and must not create ranges.
	return !(volume === 0 && open === high && high === low && low === close);
}

/**
 * Calculate one observed high/low range for each regular U.S. cash session in the bar series.
 */
export function calculateUsSessionRanges(bars) {
	if (!Array.isArray(bars) || bars.length === 0) return [];

	const bySession = new Map();
	for (let index = 0; index < bars.length; index++) {
		const bar = bars[index];
		if (!isUsableCandle(bar)) continue;
		const sessionKey = getUsSessionKey(bar.time);
		if (!sessionKey) continue;

		const high = Number(bar.high);
		const low = Number(bar.low);
		const existing = bySession.get(sessionKey);
		if (!existing) {
			bySession.set(sessionKey, {
				sessionKey,
				firstIndex: index,
				lastIndex: index,
				high,
				low,
			});
			continue;
		}

		existing.lastIndex = index;
		existing.high = Math.max(existing.high, high);
		existing.low = Math.min(existing.low, low);
	}

	return Array.from(bySession.values());
}
