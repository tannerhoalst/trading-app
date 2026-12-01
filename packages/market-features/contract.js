export const TIMEFRAMES = {
	"1m": 60,
	"5m": 300,
	"15m": 900,
	"30m": 1800,
	"1h": 3600,
	"4h": 14400,
	"1d": 86400,
};

export const DEFAULT_TIMEFRAME = "5m";

export const TRADE_DELTA_FIELDS = [
	"perpDelta",
	"spotDelta",
	"perpVolume",
	"spotVolume",
	"deltaComplete",
	"deltaEndTime",
	"tradeCount",
	"tradeCoverageMask",
	"deltaFinalized",
];

export const FEATURE_STREAM_SCHEMA = 2;
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;
export const PRICE_HISTORY_MINUTES = CHART_HISTORY_MINUTES + 1440 * 5 + 5;

export const WINDOW_POLICY = Object.freeze({
	id: "minute-window-v1",
	minutes: PRICE_HISTORY_MINUTES,
	anchor: "input-cutoff-minute",
});
export const AGGREGATE_VENUES = Object.freeze([
	"binance",
	"bybit",
	"okx",
	"hyperliquid",
	"coinbase",
	"kraken",
]);
// Venue bit positions are durable, including Coinbase's spot-only slot.
export const PERP_INDICES = Object.freeze(AGGREGATE_VENUES.flatMap((venue, index) =>
    venue === "coinbase" ? [] : [index]));
export const FULL_VENUE_MASK = PERP_INDICES.reduce((mask, i) => mask | (1 << i), 0);
export const FULL_TRADE_MASK = AGGREGATE_VENUES.reduce((mask, venue, i) => mask | ((venue === "coinbase" ? 2 : 3) << (2 * i)), 0);
export const ELIGIBILITY_POLICY = Object.freeze({
	id: "complete-inputs-v2",
	max_source_age_ms: 120000,
	max_feed_age_ms: 120000,
	max_publication_age_ms: 10000,
	warmup_bars: 1440,
	required_trade_mask: FULL_TRADE_MASK,
});
export const REQUIRED_FEEDS = Object.freeze(
	AGGREGATE_VENUES.flatMap((venue) =>
		(venue === "coinbase" ? ["spot"] : ["spot", "perpetual", "open_interest", "funding"]).map(
			(leg) => `${venue}:${leg}`,
		),
	),
);
