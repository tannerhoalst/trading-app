import {
	ELIGIBILITY_POLICY as policy,
	AGGREGATE_VENUES,
	REQUIRED_FEEDS,
	TIMEFRAMES,
} from "./contract.js";

export function eligibility({
	bars,
	timeframe,
	cutoffMs,
	latestMinuteMs,
	feeds = [],
}) {
	const reasons = [];
	const last = bars.at(-1);
	const sourceAge = Number.isFinite(latestMinuteMs)
		? Math.max(0, cutoffMs - latestMinuteMs)
		: null;
	if (sourceAge === null || sourceAge > policy.max_source_age_ms)
		reasons.push("stale_market_data");
	if (!last) reasons.push("no_closed_candle");
	else {
		if (
			cutoffMs - (last.time + TIMEFRAMES[timeframe] * 1000) >
			TIMEFRAMES[timeframe] * 1000 + 120000
		)
			reasons.push("stale_decision_candle");
		if (!last.coverage?.priceComplete) reasons.push("missing_price_minutes");
		if (
			!last.deltaComplete ||
			!last.deltaFinalized ||
			last.tradeCoverageMask !== policy.required_trade_mask
		)
			reasons.push("incomplete_trade_coverage");
		if (!last.coverage?.openInterestComplete)
			reasons.push("incomplete_open_interest");
		if (!last.coverage?.fundingComplete) reasons.push("incomplete_funding");
		if (
			last.rollingBands?.sampleCount < policy.warmup_bars ||
			last.rollingBands?.partial !== false ||
			last.rollingCvd?.sampleCount < policy.warmup_bars ||
			last.rollingCvd?.partial !== false
		)
			reasons.push("incomplete_feature_warmup");
	}
	const warmup = bars.slice(-policy.warmup_bars);
	if (
		warmup.some(
			(bar, i) =>
				i > 0 && bar.time - warmup[i - 1].time !== TIMEFRAMES[timeframe] * 1000,
		)
	)
		reasons.push("missing_feature_observations");
	const observations = new Map(feeds.map((f) => [f.key, f]));
	const feedAges = REQUIRED_FEEDS.map((key) => {
		const feed = observations.get(key);
		const age = Number.isSafeInteger(feed?.received_at_ms)
			? cutoffMs - feed.received_at_ms
			: null;
		const fresh =
			age !== null &&
			age >= 0 &&
			age <= policy.max_feed_age_ms &&
			feed.connected === true;
		if (!fresh) reasons.push(`unavailable_feed:${key}`);
		return { key, age_ms: age, connected: feed?.connected === true, fresh };
	});
	const missingTradeFeeds = AGGREGATE_VENUES.flatMap((venue, index) =>
		["perpetual", "spot"].flatMap((market, leg) => {
			const bit = 1 << (index * 2 + leg);
			return policy.required_trade_mask & bit &&
				!((last?.tradeCoverageMask ?? 0) & bit)
				? [venue + ":" + market]
				: [];
		}),
	);
	const priceFeeds = feedAges.filter((f) => f.key === "binance:perpetual");
	const priceReasons = reasons.filter((reason) =>
		[
			"stale_market_data",
			"no_closed_candle",
			"stale_decision_candle",
			"missing_price_minutes",
			"unavailable_feed:binance:perpetual",
		].includes(reason),
	);
	if (!last?.priceVerified) priceReasons.push("unverified_binance_price");
	return {
		missing_trade_feeds: missingTradeFeeds,
		price_only: {
			policy: "binance-ohlc-v1",
			eligible_for_decision: !priceReasons.length,
			reasons: priceReasons,
			source_age_ms: sourceAge,
			feeds: priceFeeds,
		},
		policy: policy.id,
		eligible_for_decision: reasons.length === 0,
		reasons,
		source_age_ms: sourceAge,
		feeds: feedAges,
	};
}

/** Actual decisions are stamped by the consumer after receipt, never backdated to an input cutoff. */
export function bindDecision(publication, decisionTimeMs) {
	if (
		!Number.isSafeInteger(publication.published_at_ms) ||
		!Number.isSafeInteger(publication.input_cutoff_ms) ||
		!Number.isSafeInteger(publication.feature_ready_at_ms) ||
		publication.feature_ready_at_ms < publication.input_cutoff_ms ||
		publication.published_at_ms < publication.feature_ready_at_ms ||
		!Number.isSafeInteger(decisionTimeMs) ||
		decisionTimeMs < publication.published_at_ms
	)
		throw new Error("Decision precedes feature publication");
	if (
		!publication.eligibility?.eligible_for_decision ||
		decisionTimeMs - publication.published_at_ms > policy.max_publication_age_ms
	)
		throw new Error("Feature publication is not eligible for a decision");
	const eligibilityAtDecision = publication.eligibility.feeds.every(
		(f) =>
			f.fresh &&
			f.age_ms + decisionTimeMs - publication.input_cutoff_ms <=
				policy.max_feed_age_ms,
	);
	if (
		!eligibilityAtDecision ||
		publication.eligibility.source_age_ms +
			decisionTimeMs -
			publication.input_cutoff_ms >
			policy.max_source_age_ms
	)
		throw new Error("Inputs became stale before decision");
	return structuredClone({ ...publication, decision_time_ms: decisionTimeMs });
}
