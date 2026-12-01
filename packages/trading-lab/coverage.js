import { firstDecision, decisionSchedule } from "./schedule.js";
const DAY = 86400000;
const dateOf = (ms) => new Date(ms).toISOString().slice(0, 10);

// Count unique decision slots, including missing slots at both ends of the fold.
export function validationCoverage(
	rows,
	start,
	end,
	schedule = decisionSchedule,
) {
	const interval = schedule.interval_ms;
	const observed = new Set();
	for (const row of rows) {
		const cutoff = row.publication?.input_cutoff_ms ?? row.at_ms;
		const slot =
			Math.floor((cutoff - schedule.offset_ms) / interval) * interval +
			schedule.offset_ms;
		if (slot >= start && slot < end) observed.add(slot);
	}
	const segments = [];
	let run = 0,
		longest = 0;
	for (let from = start; from < end; from += DAY) {
		const to = Math.min(from + DAY, end);
		let scheduled = 0,
			labeled = 0;
		for (let t = firstDecision(from, schedule); t < to; t += interval) {
			scheduled++;
			if (observed.has(t)) {
				labeled++;
				run = 0;
			} else {
				longest = Math.max(longest, ++run);
			}
		}
		segments.push({ from_ms: from, to_ms: to, scheduled, labeled });
	}
	return {
		segments,
		longest_unlabeled_slots: longest,
		longest_unlabeled_ms: longest * interval,
	};
}

// One compact observation per publication. Labels can finish out of order.
export class DecisionCoverage {
	constructor(schedule = decisionSchedule) {
		this.schedule = schedule;
		this.rows = [];
	}
	record(row) {
		this.rows.push({
			at: row.input_cutoff_ms,
			eligible: row.eligible,
			entry: Boolean(row.entry_quote_id),
			exit: row.accepted,
			reasons: row.reasons,
			missing: row.missing_trade_feeds,
			bands: row.coverage?.bands_samples,
			cvd: row.coverage?.cvd_samples,
			oi: row.coverage?.oi_samples,
			bandsPartial: row.coverage?.bands_partial,
			cvdPartial: row.coverage?.cvd_partial,
		});
	}
	count(from, to) {
		const first = firstDecision(from, this.schedule);
		const totals = {
			scheduled: Math.max(
				0,
				Math.ceil((to - first) / this.schedule.interval_ms),
			),
			decisions: 0,
			eligible: 0,
			matched_entry: 0,
			labeled_rows: 0,
			rejection_counts: {},
			missing_trade_feeds: {},
			warmup_samples: {},
			incomplete_indicators: { bands: 0, cvd: 0, oi: 0 },
		};
		for (const r of this.rows) {
			if (r.at < from || r.at >= to) continue;
			totals.decisions++;
			if (r.eligible) totals.eligible++;
			if (r.entry) totals.matched_entry++;
			if (r.exit) totals.labeled_rows++;
			for (const [items, counts] of [
				[r.reasons, totals.rejection_counts],
				[r.missing, totals.missing_trade_feeds],
			])
				for (const key of new Set(items)) counts[key] = (counts[key] ?? 0) + 1;
			for (const key of ["bands", "cvd", "oi"]) {
				if (r[key] !== 1440 || r[key + "Partial"] === true)
					totals.incomplete_indicators[key]++;
				if (!Number.isSafeInteger(r[key])) continue;
				const prior = totals.warmup_samples[key];
				totals.warmup_samples[key] = {
					min: Math.min(r[key], prior?.min ?? r[key]),
					max: Math.max(r[key], prior?.max ?? r[key]),
				};
			}
		}
		return totals;
	}
	daily(from, to) {
		const days = [];
		for (let start = from; start < to;) {
			const next = Math.min(to, (Math.floor(start / DAY) + 1) * DAY);
			days.push({ day: dateOf(start), ...this.count(start, next) });
			start = next;
		}
		return days;
	}
}

// Clocks and repeatedly publishing an old revision cannot bridge an outage.
// Each retained interval has evidence from a book observation or a durable input.
export class RecordingCoverage {
	constructor(interval) {
		this.interval = interval;
		this.buckets = new Set();
		this.first = Infinity;
		this.last = -Infinity;
	}
	observe(event) {
		const at =
			event.type === "market" || event.type === "disconnect"
				? event.available_at_ms
				: event.type === "feature" && event.publication.through_sequence > 0
					? event.publication.durable_available_at_ms
					: null;
		if (!Number.isSafeInteger(at) || at <= 0 || at > event.available_at_ms)
			return;
		this.first = Math.min(this.first, at);
		this.last = Math.max(this.last, at);
		this.buckets.add(Math.floor(at / this.interval) * this.interval);
	}
	spans(witnessed) {
		const islands = [];
		for (const t of [...this.buckets].sort((a, b) => a - b)) {
			if (islands.at(-1)?.to_ms === t) islands.at(-1).to_ms += this.interval;
			else islands.push({ from_ms: t, to_ms: t + this.interval });
		}
		const spans = [];
		const bounds = witnessed ?? [{ from_ms: this.first, to_ms: this.last }];
		for (const bound of bounds)
			for (const island of islands) {
				const from_ms = Math.max(bound.from_ms, island.from_ms),
					to_ms = Math.min(bound.to_ms, island.to_ms);
				if (from_ms < to_ms) spans.push({ from_ms, to_ms });
			}
		return spans;
	}
}
