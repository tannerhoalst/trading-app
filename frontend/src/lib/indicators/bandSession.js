const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
// Matches the backend's Monday 13:30 UTC reset until its profile arrives.
export const DEFAULT_BAND_SESSION_ANCHOR = Date.UTC(1970, 0, 5, 13, 30);

export function bandSession(bar, sessionAnchor = DEFAULT_BAND_SESSION_ANCHOR) {
	const time = bar.bandTime ?? bar.time;
	return Number.isFinite(time) ? Math.floor((time - sessionAnchor) / WEEK_MS) : null;
}
