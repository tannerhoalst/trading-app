import {
	ELIGIBILITY_POLICY,
	FULL_TRADE_MASK,
	REQUIRED_FEEDS,
	WINDOW_POLICY,
} from "../market-features/contract.js";
import { featureHash } from "./tape.js";
export const START = 1800000000000;
export function publication(at, close = 70000, open = 69900) {
	const barTime = Math.floor(at / 300000) * 300000 - 300000;
	const eligibility = {
		policy: ELIGIBILITY_POLICY.id,
		eligible_for_decision: true,
		reasons: [],
		source_age_ms: 60000,
		feeds: REQUIRED_FEEDS.map((key) => ({
			key,
			age_ms: 0,
			connected: true,
			fresh: true,
		})),
	};
	return {
		schema_version: 2,
		feature_schema_version: 2,
		symbol: "BTCUSDT",
		timeframe: "5m",
		feature_artifact_sha256: featureHash(),
		through_sequence: Math.floor(at / 300000),
		journal_hash: "a".repeat(64),
		durable_available_at_ms: at - 1,
		input_cutoff_ms: at,
		feature_ready_at_ms: at + 50,
		published_at_ms: at + 100,
		served_at_ms: at + 100,
		decision_time_ms: null,
		window_policy: WINDOW_POLICY,
		eligibility,
		decision: {
			features: {
				time: barTime,
				open,
				high: Math.max(open, close),
				low: Math.min(open, close),
				close,
				closed: true,
				deltaComplete: true,
				deltaFinalized: true,
				tradeCoverageMask: FULL_TRADE_MASK,
				coverage: {
					expectedMinutes: 5,
					observedMinutes: 5,
					priceComplete: true,
					openInterestComplete: true,
					fundingComplete: true,
				},
				rollingBands: { vwap: 70000, sampleCount: 1440, partial: false },
				rollingCvd: { score: 1, sampleCount: 1440, partial: false },
			},
		},
	};
}
export function market(
	at,
	p = 70000,
	size = "1.00000000",
	id = `market:${at}`,
) {
	return {
		id,
		type: "market",
		symbol: "BTCUSDT",
		venue: "binance",
		available_at_ms: at,
		exchange_at_ms: at,
		bids: [[(p - 1).toFixed(6), size]],
		asks: [[(p + 1).toFixed(6), size]],
		liquidity: "synthetic_depth",
	};
}
export function demoEvents(count = 36) {
	const result = [];
	for (let i = 0; i < count; i++) {
		const at = START + i * 300000,
			close = 70000 + (i % 12 < 6 ? i % 6 : 12 - (i % 12)) * 80,
			open = close + (i % 12 < 6 ? -80 : 80);
		result.push(market(at, close));
		result.push({
			id: `feature:${at}`,
			type: "feature",
			available_at_ms: at + 100,
			publication: publication(at, close, open),
		});
		result.push(market(at + 300, close + 1));
		result.push(market(at + 600, close + 3));
		if (i === 20)
			result.push({
				id: "fixture-funding",
				type: "funding",
				available_at_ms: at + 700,
				effective_at_ms: at + 700,
				rate: "0.00010000",
				mark_price: close.toFixed(6),
			});
	}
	result.push({
		id: "end",
		type: "clock",
		available_at_ms: START + count * 300000,
	});
	return result;
}
