// Shared by chart rendering, immutable dataset replay, and headless live inference.
import { aggregateCandles, TIMEFRAMES } from "./timeframes.js";
import { rollingHurst } from "./hurst.js";
import { RollingBands } from "./rollingBands.js";
import { openInterestCandle } from "./openInterest.js";
import { rollingDistribution } from "./rollingDistribution.js";
import { CVD_WINDOW_BARS, rollingCvd } from "./rollingCvd.js";
import { historicalRowToBar } from "./protocol.js";

import { WINDOW_POLICY } from "./contract.js";
import { windowRows, windowBounds } from "./window.js";
import { eligibility } from "./eligibility.js";
export { bindDecision } from "./eligibility.js";
export const FEATURE_SCHEMA_VERSION = 2;
export const FEATURE_FILES = [
	"index.js",
	"hurst.js",
	"rollingBands.js",
	"rollingDistribution.js",
	"rollingCvd.js",
	"openInterest.js",
	"timeframes.js",
	"protocol.js",
	"timestamp.js",
	"cli.mjs",
	"contract.js",
	"incrementalChart.js",
	"chart.js",
	"usSessionRange.js",
	"worker.mjs",
	"wire.js",
	"window.js",
	"eligibility.js",
	"package.json",
];

export function buildFeatureBars(minutes, timeframe = "5m", cutoffMs = null) {
	if (!TIMEFRAMES[timeframe]) throw new Error("Unsupported feature timeframe");
	const history = aggregateCandles(minutes, timeframe, cutoffMs);
	const bandState = new RollingBands();
	const cvd = rollingCvd(history);
	const observeOI = rollingDistribution(CVD_WINDOW_BARS);
	const hurst = timeframe === "5m" ? rollingHurst(history) : [];
	const bars = history.map((bar, index) => ({
		...bar,
		openInterestZScore: observeOI(openInterestCandle(bar)?.close ?? null)
			.zScore,
		hurstExponent: hurst[index] ?? null,
		rollingBands: bandState.update(bar, bar.bandInput),
		rollingCvd: cvd[index],
	}));
	return { bars, history, bandState };
}

/** Stored minute timestamps are seconds; the shared chart/feature boundary is milliseconds. */
export function storedRowToBar(row) {
	if (
		!Number.isSafeInteger(row.candle_open_time) ||
		row.candle_open_time < 0 ||
		row.candle_open_time % 60 !== 0
	)
		throw new Error("Invalid stored minute timestamp");
	return historicalRowToBar({
		...row,
		candle_open_time: row.candle_open_time * 1000,
		funding: row.derivatives,
	});
}

/** A decision consumes a pinned knowledge prefix, never the mutable corrected-history cache. */
export function decisionFromSnapshot(snapshot, timeframe = "5m") {
	if (
		snapshot.schema_version !== 2 ||
		snapshot.feature_schema_version !== FEATURE_SCHEMA_VERSION
	)
		throw new Error("Unsupported dataset or feature schema");
	const cutoff = snapshot.input_cutoff_ms ?? snapshot.as_of_ms;
	if (
		!Number.isSafeInteger(cutoff) ||
		!Number.isSafeInteger(snapshot.through_sequence)
	)
		throw new Error("Invalid decision boundary");
	const selected = windowRows(
		snapshot.rows,
		cutoff,
		snapshot.window_policy ?? WINDOW_POLICY,
	);
	const minutes = selected
		.map(storedRowToBar)
		.filter((bar) => bar.time + 60_000 <= cutoff);
	const { bars } = buildFeatureBars(minutes, timeframe, cutoff);
	const closed = bars.filter((bar) => bar.closed);
	return decisionFromBars(
		snapshot,
		timeframe,
		cutoff,
		minutes.at(-1)?.time,
		closed,
	);
}

export function decisionFromBars(
	snapshot,
	timeframe,
	cutoff,
	latestMinuteMs,
	closed,
) {
	return {
		feature_schema_version: FEATURE_SCHEMA_VERSION,
		symbol: snapshot.symbol,
		as_of_ms: cutoff,
		input_cutoff_ms: cutoff,
		decision_time_ms: null,
		durable_available_at_ms: snapshot.available_through_ms ?? 0,
		window_policy: WINDOW_POLICY,
		...windowBounds(cutoff),
		through_sequence: snapshot.through_sequence,
		journal_hash: snapshot.journal_hash,
		timeframe,
		eligibility: eligibility({
			bars: closed,
			timeframe,
			cutoffMs: cutoff,
			latestMinuteMs,
			feeds: snapshot.feed_health ?? [],
		}),
		bars: closed,
	};
}

/** State advances only at a durable commit marker; a partial page cannot publish a decision. */
export class FeatureEngine {
	constructor(snapshot, { maxMinutes = WINDOW_POLICY.minutes } = {}) {
		if (maxMinutes !== WINDOW_POLICY.minutes)
			throw new Error("Feature retention must match versioned window policy");
		if (
			snapshot.schema_version !== 2 ||
			snapshot.feature_schema_version !== FEATURE_SCHEMA_VERSION
		)
			throw new Error("Unsupported feature snapshot");
		this.symbol = snapshot.symbol;
		this.sequence = snapshot.through_sequence;
		this.hash = snapshot.journal_hash;
		this.availableAt = snapshot.available_through_ms ?? snapshot.as_of_ms;
		this.cutoffAt = snapshot.as_of_ms;
		this.feeds = structuredClone(snapshot.feed_health ?? []);
		this.rows = new Map(
			windowRows(
				snapshot.rows,
				snapshot.as_of_ms,
				snapshot.window_policy ?? WINDOW_POLICY,
			).map((row) => [row.candle_open_time, structuredClone(row)]),
		);
		this.pending = new Map();
		this.pendingCount = 0;
		this.pendingFeeds = [];
	}
	apply(record) {
		if (
			![1, 2].includes(record.schema_version) ||
			record.symbol !== this.symbol ||
			record.sequence !== this.sequence + 1 ||
			record.previous_hash !== this.hash
		)
			throw new Error("Feature input identity or revision gap");
		if (
			!Number.isSafeInteger(record.durable_at_ms) ||
			record.durable_at_ms < this.availableAt ||
			(this.pendingCount > 0 && record.durable_at_ms !== this.pendingDurableAt)
		)
			throw new Error("Missing or decreasing durable knowledge time");
		if (!["minutes", "commit"].includes(record.event.kind))
			throw new Error("Expected minute revisions or commit");
		if (
			record.event.kind === "commit" &&
			(record.event.through_sequence !== this.sequence ||
				record.event.through_hash !== this.hash ||
				record.event.durable_at_ms !== record.durable_at_ms)
		)
			throw new Error("Invalid durable commit marker");
		this.sequence = record.sequence;
		this.hash = record.checksum;
		if (record.event.kind === "minutes") {
			this.pendingCount++;
			this.pendingDurableAt = record.durable_at_ms;
			const cutoff = Math.max(this.cutoffAt, record.durable_at_ms);
			for (const row of windowRows(record.event.rows, cutoff))
				this.pending.set(row.candle_open_time, structuredClone(row));
			this.pendingFeeds = structuredClone(record.event.feed_health ?? []);
			return false;
		}
		for (const [time, row] of this.pending) this.rows.set(time, row);
		if (this.pendingCount) this.feeds = this.pendingFeeds;
		this.pending.clear();
		this.pendingCount = 0;
		this.availableAt = record.durable_at_ms;
		this.cutoffAt = Math.max(this.cutoffAt, this.availableAt);
		this.rows = new Map(
			windowRows([...this.rows.values()], this.cutoffAt).map((row) => [
				row.candle_open_time,
				row,
			]),
		);
		return true;
	}
	decision(atMs = this.cutoffAt, timeframe = "5m") {
		if (this.pendingCount)
			throw new Error("Incomplete durable batch; await commit marker");
		if (atMs < this.cutoffAt)
			throw new Error("Earlier decisions require an as-of dataset");
		return decisionFromSnapshot(
			{
				schema_version: 2,
				feature_schema_version: 2,
				symbol: this.symbol,
				as_of_ms: atMs,
				available_through_ms: this.availableAt,
				feed_health: this.feeds,
				through_sequence: this.sequence,
				journal_hash: this.hash,
				rows: [...this.rows.values()],
			},
			timeframe,
		);
	}
}

export function replayDecision(
	records,
	symbol,
	atMs,
	timeframe = "5m",
	throughSequence = Number.MAX_SAFE_INTEGER,
) {
	const engine = new FeatureEngine({
		schema_version: 2,
		feature_schema_version: 2,
		symbol,
		as_of_ms: 0,
		through_sequence: 0,
		journal_hash: "",
		rows: [],
	});
	for (const record of records) {
		if (!Number.isSafeInteger(record.durable_at_ms))
			throw new Error("Replay requires durable availability evidence");
		if (record.durable_at_ms > atMs || record.sequence > throughSequence) break;
		engine.apply(record);
	}
	return engine.decision(atMs, timeframe);
}

/** Compact immutable input for one decision; chart arrays remain available for rendering/research. */
export function decisionVector(decision) {
	const { bars, ...identity } = decision;
	return { ...identity, features: bars.at(-1) ?? null };
}
