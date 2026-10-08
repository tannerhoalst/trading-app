const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
// Matches the backend's Monday 13:30 UTC reset until its profile arrives.
export const DEFAULT_BAND_SESSION_ANCHOR = Date.UTC(1970, 0, 5, 13, 30);

export const BAND_PERIODS = {
	'1m': 'day',
	'5m': 'week',
	'15m': 'month',
	'30m': 'month',
	'1h': 'quarter',
	'4h': 'year',
	'1d': 'year'
};

export function bandPeriodStart(time, timeframe, sessionAnchor = DEFAULT_BAND_SESSION_ANCHOR) {
	const period = BAND_PERIODS[timeframe];
	if (!period) throw new Error(`Unsupported band timeframe: ${timeframe}`);
	if (period === 'week')
		return sessionAnchor + Math.floor((time - sessionAnchor) / WEEK_MS) * WEEK_MS;
	const date = new Date(time);
	const year = date.getUTCFullYear();
	const month = date.getUTCMonth();
	if (period === 'day') return Date.UTC(year, month, date.getUTCDate());
	if (period === 'month') return Date.UTC(year, month, 1);
	if (period === 'quarter') return Date.UTC(year, Math.floor(month / 3) * 3, 1);
	return Date.UTC(year, 0, 1);
}

export function bandSession(bar, sessionAnchor = DEFAULT_BAND_SESSION_ANCHOR) {
	if (Number.isFinite(bar.bandSessionStart)) return bar.bandSessionStart;
	const time = bar.bandTime ?? bar.time;
	return Number.isFinite(time) ? Math.floor((time - sessionAnchor) / WEEK_MS) : null;
}
