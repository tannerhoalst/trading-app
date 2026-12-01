import defaults from "./schedule.json" with { type: "json" };
export const decisionSchedule = Object.freeze(defaults);
export function firstDecision(
	at,
	{ interval_ms, offset_ms } = decisionSchedule,
) {
	return Math.ceil((at - offset_ms) / interval_ms) * interval_ms + offset_ms;
}
