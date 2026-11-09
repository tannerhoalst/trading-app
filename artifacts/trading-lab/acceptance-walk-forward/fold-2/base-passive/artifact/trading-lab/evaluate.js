import { fitRidge, model, vector } from "./models.js";
import { hash } from "./canonical.js";
import { publicationEligibility } from "./engine.js";
import { integer } from "./fixed.js";

export function chronologicalFolds(
	rows,
	{ train_ms, test_ms, embargo_ms, holdout_start_ms },
) {
	for (const value of [train_ms, test_ms, embargo_ms, holdout_start_ms])
		if (!Number.isSafeInteger(value) || value < 0)
			throw new Error("Invalid chronological design");
	if (!train_ms || !test_ms) throw new Error("Empty fold");
	for (let i = 0; i < rows.length; i++)
		if (
			!Number.isSafeInteger(rows[i].at_ms) ||
			!Number.isSafeInteger(rows[i].label_end_ms) ||
			rows[i].label_end_ms <= rows[i].at_ms ||
			(i && rows[i].at_ms <= rows[i - 1].at_ms)
		)
			throw new Error("Invalid label interval/order");
	const folds = [];
	if (!rows.length) return folds;
	for (
		let start = rows[0].at_ms + train_ms + embargo_ms;
		start + test_ms <= holdout_start_ms;
		start += test_ms
	) {
		const train = rows.filter(
			(r) =>
				r.at_ms < start - embargo_ms && r.label_end_ms < start - embargo_ms,
		);
		const test = rows.filter(
			(r) =>
				r.at_ms >= start &&
				r.at_ms < start + test_ms &&
				r.label_end_ms < Math.min(start + test_ms, holdout_start_ms),
		);
		if (train.length >= 8 && test.length >= 2)
			folds.push({ train, test, start_ms: start, end_ms: start + test_ms });
	}
	return folds;
}
export function evaluateRows(rows, design) {
	const folds = chronologicalFolds(rows, design),
		results = [];
	for (const fold of folds) {
		const weights = fitRidge(fold.train),
			trainedThrough = Math.max(...fold.train.map((r) => r.label_end_ms));
		const candidate = model("price_only", {
			weights,
			training: {
				through_ms: trainedThrough,
				dataset_sha256: hash(
					fold.train.map(({ at_ms, label_end_ms, x, y }) => ({
						at_ms,
						label_end_ms,
						x,
						y,
					})),
				),
				design_sha256: hash(design),
			},
		});
		const predictions = fold.test.map((r) => ({
			at_ms: r.at_ms,
			forecast: candidate.predict(r.publication).score,
			observed: r.y,
		}));
		results.push({
			start_ms: fold.start_ms,
			end_ms: fold.end_ms,
			train_rows: fold.train.length,
			test_rows: fold.test.length,
			trained_through_ms: trainedThrough,
			model: candidate.artifact,
			model_id: candidate.id,
			mean_squared_error:
				predictions.reduce((s, r) => s + (r.forecast - r.observed) ** 2, 0) /
				predictions.length,
			predictions,
		});
	}
	return {
		schema_version: 1,
		design,
		design_sha256: hash(design),
		folds: results,
		status: results.length ? "research_only" : "insufficient_data",
		holdout_opened: false,
		promotion_eligible: false,
		note: "Predictive validation only. Candidate artifacts must also pass the identical execution simulator and pessimistic cost scenarios.",
	};
}
export function labeledRows(
	events,
	{
		horizon_ms = 300000,
		entry_latency_ms = 150,
		taker_fee_bps = 5,
		impact_bps = 2,
		order_ttl_ms = 5000,
		max_market_age_ms = 2000,
	} = {},
) {
	integer(horizon_ms, "label horizon", 1, 86400000);
	integer(entry_latency_ms, "entry latency", 1, 60000);
	integer(order_ttl_ms, "order TTL", entry_latency_ms + 1, 120000);
	integer(max_market_age_ms, "market age", 1, 120000);
	integer(taker_fee_bps, "fees", 0, 1000);
	integer(impact_bps, "impact", 0, 1000);
	const quotes = events.filter((e) => e.type === "market");
	const rows = [];
	for (const e of events.filter((e) => e.type === "feature")) {
		const p = e.publication;
		if (
			!publicationEligibility(p, e.available_at_ms + entry_latency_ms).eligible
		)
			continue;
		const entry = quotes.find(
			(q) =>
				q.available_at_ms > e.available_at_ms + entry_latency_ms &&
				q.exchange_at_ms > e.available_at_ms + entry_latency_ms &&
				q.available_at_ms <= e.available_at_ms + order_ttl_ms &&
				q.available_at_ms >= q.exchange_at_ms &&
				q.available_at_ms - q.exchange_at_ms <= max_market_age_ms,
		);
		if (!entry) continue;
		const exit = quotes.find(
			(q) =>
				q.available_at_ms >= entry.available_at_ms + horizon_ms &&
				q.exchange_at_ms >= entry.exchange_at_ms + horizon_ms &&
				q.available_at_ms <=
					entry.available_at_ms + horizon_ms + order_ttl_ms &&
				q.available_at_ms >= q.exchange_at_ms &&
				q.available_at_ms - q.exchange_at_ms <= max_market_age_ms,
		);
		if (!exit) continue;
		const buy = Number(entry.asks[0][0]),
			sell = Number(exit.bids[0][0]);
		const entryBid = Number(entry.bids[0][0]),
			exitAsk = Number(exit.asks[0][0]),
			cost = (2 * (taker_fee_bps + impact_bps)) / 10000;
		rows.push({
			at_ms: e.available_at_ms,
			label_end_ms: exit.available_at_ms,
			x: vector(p),
			y: Math.log((sell + exitAsk) / (buy + entryBid)),
			net_long: Math.log(sell / buy) - cost,
			net_short: Math.log(entryBid / exitAsk) - cost,
			publication: p,
		});
	}
	return rows;
}
