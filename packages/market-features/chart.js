// Server-owned chart features. Presentation receives values, never indicator algorithms.
import {
	buildFeatureBars,
	storedRowToBar,
	decisionFromSnapshot,
	decisionVector,
} from "./index.js";
import { CHART_HISTORY_MINUTES } from "./contract.js";
import { windowRows } from "./window.js";
import { getIntervalStart } from "./timeframes.js";
import { calculateUsSessionRanges } from "./usSessionRange.js";

export function chartFeatures(snapshot, timeframe, nowMs = snapshot.as_of_ms) {
	const minutes = windowRows(snapshot.rows, nowMs).map(storedRowToBar);
	const last = minutes.at(-1)?.time ?? nowMs;
	const from = Math.max(
		0,
		getIntervalStart(last - (CHART_HISTORY_MINUTES - 1) * 60_000, timeframe),
	);
	const all = buildFeatureBars(minutes, timeframe, nowMs).bars;
	const bars = all.filter((bar) => bar.time >= from);
	return {
		timeframe,
		from_ms: from,
		bars,
		us_session_ranges: calculateUsSessionRanges(bars),
		decision: decisionVector(
			decisionFromSnapshot({ ...snapshot, as_of_ms: nowMs }, timeframe),
		),
	};
}
