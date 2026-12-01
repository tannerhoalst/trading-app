import fs from "node:fs";
import path from "node:path";
import { readAudit } from "./audit.js";
import { DecisionCoverage } from "./coverage.js";
import { labelCollector } from "./evaluate.js";
import { featureHash } from "./tape.js";

export function shadowCoverage(directory, window) {
	if (
		window &&
		(!Number.isSafeInteger(window.from_ms) ||
			!Number.isSafeInteger(window.to_ms) ||
			window.from_ms >= window.to_ms)
	)
		throw new Error("Invalid coverage window");
	const metadata = JSON.parse(
		fs.readFileSync(path.join(directory, "run.json"), "utf8"),
	);
	if (
		metadata.source.kind !== "scheduled-features-and-observed-bbo" ||
		metadata.feature_artifact_sha256 !== featureHash()
	)
		throw new Error(
			"Scheduled shadow evidence with matching feature definitions required",
		);
	const daily = new DecisionCoverage(metadata.source.schedule);
	let firstLabel = null;
	const collector = labelCollector(
		{
			...metadata.config,
			...metadata.config.risk,
			feature_profile: metadata.model.profile,
			horizon_ms: 300000,
		},
		(row) => {
			daily.record(row);
			if (
				!firstLabel &&
				row.accepted &&
				(!window ||
					(row.input_cutoff_ms >= window.from_ms &&
						row.input_cutoff_ms < window.to_ms))
			) {
				firstLabel = {
					input_cutoff_ms: row.input_cutoff_ms,
					decision_at_ms: row.at_ms,
					through_sequence: row.through_sequence,
					journal_hash: row.journal_hash,
					entry: row.entry_quote,
					exit: row.exit_quote,
				};
			}
		},
	);
	let first = null,
		last = null,
		firstSlot = Infinity,
		completed = false,
		hash = null;
	const missed = [],
		published = new Set(),
		decided = new Set();
	for (const {
		payload: { input, outputs },
		checksum,
	} of readAudit(directory)) {
		first ??= input.available_at_ms;
		last = input.available_at_ms;
		hash = checksum;
		if (input.missed_slot_ms !== undefined) {
			firstSlot = Math.min(firstSlot, input.missed_slot_ms);
			missed.push({ at_ms: input.missed_slot_ms, reason: input.reason });
		}
		if (input.type === "feature") {
			firstSlot = Math.min(firstSlot, input.publication.input_cutoff_ms);
			published.add(input.publication.input_cutoff_ms);
		}
		for (const d of outputs)
			if (d.kind === "decision") {
				const slot = d.publication.input_cutoff_ms;
				decided.add(slot);
				collector.consume(
					{
						type: "feature",
						publication: d.publication,
						available_at_ms: d.at_ms,
					},
					d,
				);
			}
		if (input.type !== "feature") collector.consume(input);
		completed = input.reason === "end_of_shadow_observation";
	}
	collector.finish();
	if (
		window &&
		(first === null || first > window.from_ms || last < window.to_ms)
	)
		throw new Error("Shadow recording does not span requested coverage window");
	const from = window?.from_ms ?? Math.min(first ?? 0, firstSlot);
	const to = window?.to_ms ?? (last === null ? 0 : last + 1);
	function periods(duration) {
		const result = [];
		for (let start = from; start < to;) {
			const end = Math.min(to, (Math.floor(start / duration) + 1) * duration);
			const inside = (at) => at >= start && at < end;
			const row = daily.count(start, end);
			row.published = [...published].filter(inside).length;
			row.undecided = [...published].filter(
				(at) => inside(at) && !decided.has(at),
			).length;
			row.missed_publications = missed.filter((m) => inside(m.at_ms)).length;
			row.unaccounted_slots =
				row.scheduled - row.published - row.missed_publications;
			result.push({ from_ms: start, to_ms: end, ...row });
			start = end;
		}
		return result;
	}
	const days = periods(86400000).map((row) => ({
		day: new Date(row.from_ms).toISOString().slice(0, 10),
		...row,
	}));
	return {
		profile: metadata.model.profile,
		audit_hash: hash,
		observed_from_ms: first,
		observed_to_ms: last,
		end_clock_recorded: completed,
		quote_source: "locally observed Binance BBO polls",
		utc_daily_coverage: days,
		utc_hourly_coverage: periods(3600000),
		first_matched_label: firstLabel,
		missed_slots: missed.filter((m) => m.at_ms >= from && m.at_ms < to),
	};
}
