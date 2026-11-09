const SECONDS_CUTOFF = 1_000_000_000_000;

/**
 * Normalize a Unix timestamp to milliseconds.
 *
 * Historical payloads currently use seconds while some live events use milliseconds. Keeping
 * that compatibility at the protocol boundary prevents timestamps from leaking into chart code.
 */
export function toEpochMilliseconds(value) {
	const timestamp = Number(value);
	if (!Number.isFinite(timestamp) || timestamp < 0) {
		throw new TypeError(`Invalid Unix timestamp: ${value}`);
	}

	return timestamp < SECONDS_CUTOFF ? timestamp * 1000 : timestamp;
}
