import { PRICE_HISTORY_MINUTES, WINDOW_POLICY } from "./contract.js";

export function windowBounds(cutoffMs) {
	if (!Number.isSafeInteger(cutoffMs) || cutoffMs < 0)
		throw new Error("Invalid input cutoff");
	const latest = Math.floor(cutoffMs / 60000) * 60000;
	return {
		input_from_ms: Math.max(0, latest - (PRICE_HISTORY_MINUTES - 1) * 60000),
		input_to_ms: latest + 60000,
	};
}
export function windowRows(rows, cutoffMs, policy = WINDOW_POLICY) {
	if (
		policy.id !== WINDOW_POLICY.id ||
		policy.minutes !== PRICE_HISTORY_MINUTES ||
		policy.anchor !== WINDOW_POLICY.anchor
	)
		throw new Error("Incompatible feature window policy");
	const bounds = windowBounds(cutoffMs);
	const selected = rows
		.filter(
			(r) =>
				r.candle_open_time * 1000 >= bounds.input_from_ms &&
				r.candle_open_time * 1000 < bounds.input_to_ms,
		)
		.sort((a, b) => a.candle_open_time - b.candle_open_time);
	if (
		selected.some(
			(r, i) =>
				!Number.isSafeInteger(r.candle_open_time) ||
				r.candle_open_time % 60 ||
				(i && selected[i - 1].candle_open_time === r.candle_open_time),
		)
	)
		throw new Error("Invalid or duplicate minute in feature window");
	return selected;
}
