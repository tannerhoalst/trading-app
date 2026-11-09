// Server-owned chart features. Presentation receives values, never indicator algorithms.
import {
	buildFeatureBars,
	storedRowToBar,
	decisionFromSnapshot,
	decisionVector,
} from "./index.js";
import { TIMEFRAMES, CHART_HISTORY_MINUTES } from "./contract.js";
import { windowRows } from "./window.js";
import { getIntervalStart } from "./timeframes.js";
import { calculateSequentialVwaps } from "./sequentialVwap.js";
import { calculateUsSessionRanges } from "./usSessionRange.js";

export function chartFeatures(snapshot, timeframe, nowMs = snapshot.as_of_ms) {
	const minutes = windowRows(snapshot.rows, nowMs).map(storedRowToBar);
	const last = minutes.at(-1)?.time ?? nowMs;
	const from = Math.max(
		0,
		getIntervalStart(last - (CHART_HISTORY_MINUTES - 1) * 60_000, timeframe),
	);
	const all = buildFeatureBars(minutes, timeframe, nowMs).bars;
	const closedBarCount = all.filter(
		(bar) => bar.time + TIMEFRAMES[timeframe] * 1000 <= nowMs,
	).length;
	const vwap = calculateSequentialVwaps(all, { closedBarCount });
	const offset = all.findIndex((bar) => bar.time >= from);
	const bars = offset < 0 ? [] : all.slice(offset);
	for (let i = 0; i < bars.length; i++)
		bars[i].sequentialVwap = {
			red: vwap.redVwap[i + offset],
			teal: vwap.tealVwap[i + offset],
		};
	// Calculate against the same input window as decisions, then clip only drawing coordinates.
	// An anchor before the visible window retains its accumulated VWAP and original timestamp.
	const segment = (s) =>
		s && s.endIndex >= offset
			? {
					...s,
					anchorTime: all[s.anchorIndex].time,
					anchorIndex: Math.max(0, s.anchorIndex - offset),
					endIndex: s.endIndex - offset,
					closedAtIndex:
						s.closedAtIndex === null ? null : s.closedAtIndex - offset,
				}
			: null;
	const sequential_vwap = {
		barCount: bars.length,
		closedBarCount: Math.max(0, closedBarCount - Math.max(0, offset)),
		segments: vwap.segments.map(segment).filter(Boolean),
		markers: vwap.markers
			.filter((m) => m.index >= offset)
			.map((m) => ({
				...m,
				index: m.index - offset,
				previousAnchorIndex:
					m.previousAnchorIndex === null || m.previousAnchorIndex < offset
						? null
						: m.previousAnchorIndex - offset,
				confirmationIndex:
					m.confirmationIndex === null ? null : m.confirmationIndex - offset,
			})),
		active: { red: segment(vwap.active.red), teal: segment(vwap.active.teal) },
	};
	return {
		timeframe,
		from_ms: from,
		bars,
		sequential_vwap,
		us_session_ranges: calculateUsSessionRanges(bars),
		decision: decisionVector(
			decisionFromSnapshot({ ...snapshot, as_of_ms: nowMs }, timeframe),
		),
	};
}
