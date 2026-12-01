import test from "node:test";
import assert from "node:assert/strict";
import { buildFeatureBars } from "../../market-features/index.js";
import {
	FULL_TRADE_MASK,
	FULL_VENUE_MASK,
} from "../../market-features/contract.js";
import { archiveBars, archiveMinute } from "../historical.js";
import { archiveEligibility } from "../historicalEligibility.js";
import { publicationEligibility } from "../engine.js";
import { labelCollector } from "../evaluate.js";
import { market, publication, START } from "../demo.js";
import {
	BOOK_PROFILE,
	ARCHIVE_MODE,
	featureSchemas,
	vector,
} from "../models.js";
import { firstDecision } from "../schedule.js";

test("five days of complete archive minutes and pre-cutoff L2 produce a labeled 13-column row", () => {
	const cutoff = firstDecision(START),
		end = cutoff - 121000,
		minutes = [];
	for (let i = 0; i < 7200; i++) {
		const t = end + (i - 7200) * 60000,
			price = 70000 + i / 10 + Math.sin(i / 6),
			oi = 100000 + Math.sin(i / 17);
		const input = {
			missing_trade_sources: [],
			price_source: "binance_rest",
			row: {
				candle_open_time: t / 1000,
				candle: {
					open: price,
					high: price + 1,
					low: price - 1,
					close: price + 0.4,
					volume: 100,
				},
				provenance: {
					candle: "futures_kline",
					open_interest: "historical_archive",
				},
				open_interest: oi,
				open_interest_ohlc: {
					open: oi,
					high: oi,
					low: oi,
					close: oi,
					venue_mask: FULL_VENUE_MASK,
					coverage_complete: true,
				},
				derivatives: { funding_rate: 0.00001, funding_venues: FULL_VENUE_MASK },
				trade_delta: {
					complete: false,
					finalized: true,
					coverage_mask: FULL_TRADE_MASK,
					universe_mask: FULL_TRADE_MASK,
					perp: Math.cos(i / 3),
					spot: Math.sin(i),
					perp_volume: 100,
					spot_volume: 50,
				},
				perp_bands: {
					certified: FULL_VENUE_MASK,
					venues: Array.from({ length: 6 }, (_, v) =>
						v === 4
							? null
							: { high: price + 1, low: price - 1, close: price, volume: 20 },
					),
				},
			},
		};
		minutes.push(archiveMinute(input));
		if (i === 200) {
			assert.equal(input.row.trade_delta.complete, false);
			assert.equal(
				archiveMinute({ ...input, missing_trade_sources: ["hyperliquid_spot"] })
					.deltaComplete,
				false,
			);
		}
	}
	const p = publication(cutoff);
	p.availability_mode = ARCHIVE_MODE;
	p.archive_contiguous_bars = 1440;
	p.archive_minutes_sha256 = "c".repeat(64);
	p.decision.features = buildFeatureBars(minutes, "5m", end).bars.at(-1);
	p.decision_book = {
		as_of_ms: cutoff,
		source_sha256: "d".repeat(64),
		availability_mode: ARCHIVE_MODE,
		venue: "binance",
		market: "perpetual",
		symbol: "BTCUSDT",
		exchange_at_ms: cutoff - 2,
		provider_received_at_ms: cutoff,
		input_received_ms: cutoff,
		spread_bps: 1.3,
		normalized_ofi_30s: 0,
	};
	assert.deepEqual(archiveEligibility(p), { eligible: true, reasons: [] });
	assert.equal(
		publicationEligibility(p, cutoff + 120, 3000, BOOK_PROFILE).eligible,
		false,
	);
	const audits = [],
		collector = labelCollector(
			{ archive: true, feature_profile: BOOK_PROFILE },
			(r) => audits.push(r),
		);
	collector.consume({
		type: "feature",
		available_at_ms: p.published_at_ms,
		publication: p,
	});
	collector.consume(market(cutoff + 300, 70000, "1.0", "entry"));
	collector.consume(market(cutoff + 300500, 70010, "1.0", "exit"));
	const [row] = collector.finish();
	assert.equal(audits[0].entry_quote_id, "entry");
	assert.equal(audits[0].exit_quote_id, "exit");
	assert.equal(row.x.length, 13);
	assert.ok(row.x.every(Number.isFinite));
	assert.equal(row.x[12], 0);
	assert.ok(row.y > 0);
	for (const change of [
		{ as_of_ms: cutoff - 1 },
		{ provider_received_at_ms: cutoff + 1 },
		{ exchange_at_ms: cutoff - 2001 },
		{ venue: "kraken" },
		{ source_sha256: "unverified" },
		{ availability_mode: undefined },
	]) {
		const bad = { ...p, decision_book: { ...p.decision_book, ...change } };
		assert.deepEqual(vector(bad, BOOK_PROFILE).slice(-2), [null, null]);
	}
	// A missing opening at an older candle close cannot erase its observed closing level.
	minutes[6004].openInterestOhlc = null;
	minutes[6004].openInterest = null;
	const recovered = archiveBars(minutes, end);
	assert.equal(recovered.at(-1).openInterestSampleCount, 1440);
	assert.deepEqual(recovered[1200].openInterestOhlc, {
		close: minutes[6004].archiveClosingOI,
		coverage_complete: false,
	});
	minutes[6000].deltaComplete = false;
	p.decision.features = buildFeatureBars(minutes, "5m", end).bars.at(-1);
	assert.ok(
		archiveEligibility(p).reasons.includes(
			"missing_feature:perp_minus_spot_cvd_zscore",
		),
	);
	assert.deepEqual(
		featureSchemas[BOOK_PROFILE].slice(0, 11),
		featureSchemas.aggregate_relative_v2,
	);
});
