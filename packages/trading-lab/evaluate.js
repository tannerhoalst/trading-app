import {
	fitRidge,
	ENTRY_RULE,
	model,
	vector,
	trainingScale,
	standardize,
	featureSchemas,
} from "./models.js";
import { archiveEligibility } from "./historicalEligibility.js";
import { RecordingCoverage, validationCoverage } from "./coverage.js";
import { decisionSchedule } from "./schedule.js";
import { trainBoosters } from "./boosting.js";
import { hash } from "./canonical.js";
import { loadConfig } from "./config.js";
import { featureHash } from "./tape.js";
import {
	publicationEligibility,
	validateMarket,
	validatePublication,
} from "./engine.js";
import { orderTiming, executableQuote } from "./orderTiming.js";
import { integer } from "./fixed.js";

const DAY = 86400000;
const evidence = Object.freeze({
	min_train_rows: 1440,
	min_test_rows: 288,
	min_train_days: 5,
	min_test_days: 1,
	min_test_segment_percent: 80,
	min_leaf_rows: 64,
});
export function evaluationDesign(design) {
	const {
		train_ms,
		test_ms,
		embargo_ms,
		holdout_start_ms,
		study_start_ms = 0,
	} = design;
	for (const value of [
		train_ms,
		test_ms,
		embargo_ms,
		holdout_start_ms,
		study_start_ms,
	])
		if (!Number.isSafeInteger(value) || value < 0)
			throw new Error("Invalid chronological design");
	if (!train_ms || !test_ms || study_start_ms >= holdout_start_ms)
		throw new Error("Empty study window");
	const limits = { ...evidence, ...design.evidence };
	for (const [key, value] of Object.entries(limits)) {
		if (
			!Object.hasOwn(evidence, key) ||
			!Number.isSafeInteger(value) ||
			value < evidence[key] ||
			(key === "min_test_segment_percent" && value > 100)
		)
			throw new Error("Invalid evidence minimum: " + key);
	}
	if (design.entry_rule !== undefined && design.entry_rule !== ENTRY_RULE)
		throw new Error("Unknown entry rule");
	if (
		design.comparison_rule !== undefined &&
		design.comparison_rule !== "paired-complete-weeks-v1"
	)
		throw new Error("Unknown comparison rule");
	return {
		...design,
		entry_rule: ENTRY_RULE,
		comparison_rule: "paired-complete-weeks-v1",
		evidence: limits,
	};
}
export function chronologicalFolds(
	rows,
	design,
	rejected = [],
	recordingSpans,
	schedule = decisionSchedule,
) {
	const {
		train_ms,
		test_ms,
		embargo_ms,
		holdout_start_ms,
		evidence: limits,
	} = evaluationDesign(design);
	if (
		!Number.isSafeInteger(schedule.interval_ms) ||
		schedule.interval_ms < 60000 ||
		schedule.interval_ms > DAY ||
		!Number.isSafeInteger(schedule.offset_ms) ||
		schedule.offset_ms < 0 ||
		schedule.offset_ms >= schedule.interval_ms
	)
		throw new Error("Invalid decision schedule");
	if (
		design.decision_schedule &&
		(design.decision_schedule.interval_ms !== schedule.interval_ms ||
			design.decision_schedule.offset_ms !== schedule.offset_ms)
	)
		throw new Error("Recording does not match the study decision schedule");
	rows = rows.filter(
		(r) =>
			r.at_ms < holdout_start_ms && r.at_ms >= (design.study_start_ms ?? 0),
	);
	for (let i = 0; i < rows.length; i++)
		if (
			!Number.isSafeInteger(rows[i].at_ms) ||
			!Number.isSafeInteger(rows[i].label_end_ms) ||
			rows[i].label_end_ms <= rows[i].at_ms ||
			(i && rows[i].at_ms <= rows[i - 1].at_ms)
		)
			throw new Error("Invalid label interval/order");
	const folds = [];
	const origin = design.study_start_ms ?? rows[0]?.at_ms;
	if (origin === undefined) return folds;
	// Callers with labeled rows alone can attest only the interval visible in those rows.
	let spans = recordingSpans;
	if (!spans) {
		const recording = new RecordingCoverage(schedule.interval_ms);
		for (const row of rows) {
			recording.observe({ type: "market", available_at_ms: row.at_ms });
			recording.observe({ type: "market", available_at_ms: row.label_end_ms });
		}
		spans = recording.spans();
	}
	for (
		let start = origin + train_ms + embargo_ms;
		start + test_ms <= holdout_start_ms;
		start += test_ms
	) {
		const train = rows.filter(
			(r) =>
				r.at_ms >= (design.study_start_ms ?? 0) &&
				r.label_end_ms < start - embargo_ms,
		);
		const test = rows.filter(
			(r) =>
				r.at_ms >= start &&
				r.at_ms < start + test_ms &&
				r.label_end_ms < Math.min(start + test_ms, holdout_start_ms),
		);
		const counts = {
			train_rows: train.length,
			test_rows: test.length,
			train_days: new Set(train.map((r) => Math.floor(r.at_ms / DAY))).size,
			test_days: new Set(test.map((r) => Math.floor(r.at_ms / DAY))).size,
		};
		const reasons = Object.keys(counts).filter(
			(key) => counts[key] < limits["min_" + key],
		);
		if (
			!spans.some(
				(span) => span.from_ms <= origin && span.to_ms >= start + test_ms,
			)
		)
			reasons.push("incomplete_recording_span");
		if (train.length < 2 * limits.min_leaf_rows)
			reasons.push("leaf_population");
		const validation = validationCoverage(
			test,
			start,
			start + test_ms,
			schedule,
		);
		if (
			validation.segments.some(
				(s) =>
					s.to_ms - s.from_ms === DAY &&
					s.labeled * 100 < limits.min_test_segment_percent * s.scheduled,
			)
		)
			reasons.push("test_segment_label_coverage");
		const window = {
			start_ms: start,
			end_ms: start + test_ms,
			validation,
			...counts,
		};
		if (reasons.length) rejected.push({ ...window, below_minimum: reasons });
		else folds.push({ train, test, ...window });
	}
	return folds;
}
export function evaluateRows(
	rows,
	design,
	recordingSpans,
	schedule = decisionSchedule,
) {
	design = evaluationDesign(design);
	const rejected = [],
		results = [];
	for (const fold of chronologicalFolds(
		rows,
		design,
		rejected,
		recordingSpans,
		schedule,
	)) {
		const scaling = trainingScale(fold.train);
		const train = fold.train.map((r) => ({
			x: standardize(r.x, scaling),
			y: r.y,
		}));
		const training = {
			...(design.availability_mode && {
				availability_mode: design.availability_mode,
				dataset_manifest_sha256: design.dataset_manifest_sha256,
			}),
			through_ms: fold.train.reduce((t, r) => Math.max(t, r.label_end_ms), 0),
			dataset_sha256: hash(
				fold.train.map(({ at_ms, label_end_ms, x, y }) => ({
					at_ms,
					label_end_ms,
					x,
					y,
				})),
			),
			design_sha256: hash(design),
		};
		const common = {
			entry_rule: design.entry_rule,
			scaling,
			training,
			profile: design.feature_profile ?? "legacy",
		};
		const ridge = model("price_only", { ...common, weights: fitRidge(train) });
		const models = { trained_ridge: ridge.artifact };
		const probes = fold.test.map((r) => standardize(r.x, scaling));
		const native = trainBoosters(train, probes, design.evidence.min_leaf_rows);
		for (const name of ["gbdt_constant", "gbdt_linear"])
			models[name] = model(name, {
				...common,
				booster: native[name].booster,
			}).artifact;
		const metrics = {};
		const predictions = fold.test.map((r) => ({
			at_ms: r.at_ms,
			observed: r.y,
			forecasts: {},
		}));
		for (const [name, serialized] of Object.entries(models)) {
			const restored = model(
				serialized.name,
				JSON.parse(JSON.stringify(serialized)),
			);
			let squaredError = 0,
				maxDifference = 0;
			for (const [i, r] of fold.test.entries()) {
				const score = restored.predict(r.publication).score;
				if (!Number.isFinite(score)) throw new Error("Non-finite model score");
				predictions[i].forecasts[name] = score;
				if (name === "trained_ridge") predictions[i].forecast = score;
				squaredError += (score - r.y) ** 2;
				if (native[name]) {
					const oracle = native[name].predictions[i];
					if (!Number.isFinite(oracle))
						throw new Error("Missing native forecast");
					maxDifference = Math.max(maxDifference, Math.abs(score - oracle));
					if (Math.abs(score - oracle) > 1e-12 * Math.max(1, Math.abs(oracle)))
						throw new Error("Native forecast parity failed: " + name);
				}
			}
			metrics[name] = {
				model_id: restored.id,
				mean_squared_error: squaredError / fold.test.length,
				...(native[name] && { native_max_absolute_error: maxDifference }),
			};
		}
		results.push({
			start_ms: fold.start_ms,
			end_ms: fold.end_ms,
			train_rows: fold.train_rows,
			test_rows: fold.test_rows,
			train_days: fold.train_days,
			test_days: fold.test_days,
			validation: fold.validation,
			trained_through_ms: training.through_ms,
			model: ridge.artifact,
			model_id: ridge.id,
			mean_squared_error: metrics.trained_ridge.mean_squared_error,
			models,
			metrics,
			predictions,
		});
	}
	return {
		schema_version: 2,
		design,
		design_sha256: hash(design),
		folds: results,
		rejected_folds: rejected,
		status: results.length ? "research_only" : "insufficient_data",
		holdout_opened: false,
		promotion_eligible: false,
	};
}
// Keep only outstanding decisions while advancing through an availability-ordered tape.
export function labelCollector(options = {}, report = () => {}) {
	const {
		horizon_ms = 300000,
		decision_latency_ms = 25,
		transport_latency_ms = 100,
		ack_latency_ms = 25,
		order_ttl_ms = 5000,
		max_market_age_ms = 2000,
		max_publication_age_ms = 3000,
		taker_fee_bps = 5,
		impact_bps = 2,
		feature_profile = "legacy",
	} = options;
	if (options.entry_latency_ms !== undefined)
		throw new Error("Specify separate decision, transport and ack latency");
	if (!Object.hasOwn(featureSchemas, feature_profile))
		throw new Error("Unknown feature profile");
	integer(horizon_ms, "label horizon", 1, 86400000);
	for (const ms of [decision_latency_ms, transport_latency_ms, ack_latency_ms])
		integer(ms, "latency", 1, 60000);
	integer(
		order_ttl_ms,
		"TTL",
		transport_latency_ms + ack_latency_ms + 1,
		120000,
	);
	integer(max_market_age_ms, "market age", 1, 120000);
	integer(taker_fee_bps, "fees", 0, 1000);
	integer(impact_bps, "impact", 0, 1000);
	const config = { ...loadConfig(), ...options };
	const artifact = featureHash();
	const seenBars = new Set();
	const pending = [],
		rows = [];
	const cost = (2 * (taker_fee_bps + impact_bps)) / 10000;
	let previous = -1,
		lastExchange = -1,
		featureSequence = 0;
	function quoteEvidence(event) {
		if (!event) return null;
		return {
			id: event.id,
			available_at_ms: event.available_at_ms,
			exchange_at_ms: event.exchange_at_ms,
			bid: event.bids[0],
			ask: event.asks[0],
			liquidity: event.liquidity ?? null,
		};
	}
	function record(task, reasons, row = null, exit = null) {
		const p = task.publication,
			f = p.decision?.features;
		report({
			at_ms: task.at_ms,
			candle_ms: f?.time ?? null,
			coverage: {
				candle: f?.coverage ?? null,
				price_verified: f?.priceVerified === true,
				trade_mask: f?.tradeCoverageMask ?? null,
				bands_samples: f?.rollingBands?.sampleCount ?? null,
				bands_partial: f?.rollingBands?.partial ?? null,
				cvd_samples: f?.rollingCvd?.sampleCount ?? null,
				cvd_partial: f?.rollingCvd?.partial ?? null,
				oi_samples: f?.openInterestSampleCount ?? null,
			},
			...(p.decision_book && { decision_book: p.decision_book }),
			...(options.archive && { publication: p }),
			input_cutoff_ms: p.input_cutoff_ms,
			through_sequence: p.through_sequence,
			journal_hash: p.journal_hash,
			x: task.x,
			eligible: task.eligible === true,
			accepted: reasons.length === 0,
			reasons,
			missing_trade_feeds: p.eligibility?.missing_trade_feeds ?? [],
			entry_quote: quoteEvidence(task.entry),
			exit_quote: quoteEvidence(exit),
			entry_quote_id: task.entry?.id ?? null,
			entry_at_ms: task.entry?.available_at_ms ?? null,
			exit_quote_id: row?.exit_quote_id ?? null,
			label_end_ms: row?.label_end_ms ?? null,
			y: row?.y ?? null,
			net_long: row?.net_long ?? null,
			net_short: row?.net_short ?? null,
		});
	}
	return {
		consume(e, recordedDecision) {
			if (e.available_at_ms < previous) throw new Error("Unordered label tape");
			previous = e.available_at_ms;
			if (e.type === "market") validateMarket(e, config);
			const market = e.type === "market" && e.exchange_at_ms >= lastExchange;
			if (market) lastExchange = e.exchange_at_ms;
			if (e.type === "disconnect") lastExchange = -1;
			for (let i = pending.length - 1; i >= 0; i--) {
				const task = pending[i];
				if (
					e.available_at_ms >= task.order.expires_ms ||
					e.type === "disconnect"
				) {
					record(task, [
						e.type === "disconnect"
							? "execution_gap"
							: task.entry
								? "exit_timeout"
								: "entry_timeout",
					]);
				} else if (
					market &&
					executableQuote(e, task.order, max_market_age_ms)
				) {
					if (!task.entry) {
						task.entry = e;
						task.order = orderTiming(
							e.available_at_ms + horizon_ms,
							transport_latency_ms,
							ack_latency_ms,
							order_ttl_ms,
						);
						continue;
					}
					const entry = task.entry;
					const ask = Number(entry.asks[0][0]),
						bid = Number(entry.bids[0][0]);
					const exitAsk = Number(e.asks[0][0]),
						exitBid = Number(e.bids[0][0]);
					const row = {
						at_ms: task.at_ms,
						x: task.x,
						publication: task.publication,
						label_end_ms: e.available_at_ms,
						entry_quote_id: entry.id,
						exit_quote_id: e.id,
						y: Math.log((exitBid + exitAsk) / (ask + bid)),
						net_long: Math.log(exitBid / ask) - cost,
						net_short: Math.log(bid / exitAsk) - cost,
					};
					if (options.retain_rows !== false) rows.push(row);
					record(task, [], row, e);
				} else continue;
				pending.splice(i, 1);
			}
			if (e.type !== "feature") return;
			const p = e.publication,
				created =
					recordedDecision?.at_ms ?? e.available_at_ms + decision_latency_ms;
			if (created < e.available_at_ms)
				throw new Error("Decision clock precedes observation");
			validatePublication(
				p,
				config.symbol,
				artifact,
				e.available_at_ms,
				featureSequence,
			);
			featureSequence = p.through_sequence;
			const result = options.archive
				? archiveEligibility(p, feature_profile)
				: publicationEligibility(
						p,
						created,
						max_publication_age_ms,
						feature_profile,
					);
			const task = {
				publication: p,
				at_ms: e.available_at_ms,
				x: p.decision?.features ? vector(p, feature_profile) : null,
				order: orderTiming(
					created,
					transport_latency_ms,
					ack_latency_ms,
					order_ttl_ms,
				),
			};
			if (recordedDecision && !recordedDecision.eligible) {
				record(task, recordedDecision.reasons);
				return;
			}
			if (!result.eligible) {
				record(task, result.reasons);
				return;
			}
			const bar = p.timeframe + ":" + p.decision.features.time;
			if (seenBars.has(bar)) {
				record(task, ["candle_already_decided"]);
				return;
			}
			seenBars.add(bar);
			task.eligible = true;
			pending.push(task);
		},
		finish() {
			for (const task of pending) record(task, ["end_of_input"]);
			pending.length = 0;
			return rows.sort((a, b) => a.at_ms - b.at_ms);
		},
	};
}
export function labeledRows(events, options) {
	const collector = labelCollector(options);
	for (const event of events) collector.consume(event);
	return collector.finish();
}
