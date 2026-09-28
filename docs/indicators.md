# Active indicators

The terminal displays four lower panes: open interest, CVD,
funding, and liquidations. Funding and trade-based indicators cover Binance, Bybit, OKX,
and Hyperliquid when fresh data is available. Liquidations use the three public feeds listed
below. Price-chart overlays remain available.

| Exchange | Spot | Perpetual / OI / implied funding | Public liquidations |
| --- | --- | --- | --- |
| Binance | BTCUSDT | BTCUSDT | Force orders (sampled) |
| Bybit | BTCUSDT | BTCUSDT linear | All-liquidation feed |
| OKX | BTC-USDT | BTC-USDT-SWAP | Liquidation orders (sampled) |
| Hyperliquid | UBTC/USDC, discovered from spot metadata | BTC | Unavailable without a node/provider |

Spot and perpetual quote notionals treat USD, USDC, and USDT at parity.

## Aggregate open interest

Open interest is normalized to BTC. OI candles accept a sample only when Binance, Bybit, OKX,
and Hyperliquid all have fresh, valid OI. A venue timeout is missing coverage, not a contraction in
open interest. Partial-venue totals remain available internally for diagnostics and other independently
weighted indicators, but never enter OI candle highs/lows. OI uses a longer freshness window than prices.

The pane draws OHLC candles in BTC: blue bodies when close >= open, red when close < open,
and gray wicks for observed highs/lows. The axis fits visible candle extremes. Each minute's first
complete-coverage observation opens the candle; subsequent complete observations update it.
Incomplete samples are skipped; a minute with no complete sample is unavailable, never carried
forward or represented as zero. Larger timeframes combine only verified minute candles.

Live `oi.ohlc` and persisted `open_interest_ohlc` carry `coverage_complete: true` to identify this
sampling rule (it does not imply uninterrupted coverage throughout the minute). Legacy OI without
this marker is hidden because its extrema may include changing venue sets. Saved files are retained,
and other historical indicators remain available. Deploy frontend/backend together; new verified OI
history accumulates after restart.

## Aggregate CVD

Each trade contributes signed quote notional:

`signed_notional = price × BTC quantity × (buyer initiated ? +1 : -1)`

The panel draws spot CVD in blue and perpetual CVD in red. Each series is independently
normalized over the visible candles: `100 × (value − visible minimum) / (visible maximum − visible minimum)`.
Both use a 0–100% axis: each line's own low is at the bottom and high at the top. Percentages
represent position within the visible range, not percentage returns or raw dollar amounts.
Panning and zooming recompute both ranges. Flat series sit at 50%; missing values break the trace.
The yellow sum and its frontend calculation are removed; the backend maintains only the two legs.
There is no dotted midline. Both legs reset at the configured weekly session anchor. Larger
chart timeframes use closing cumulative values, not a sum of cumulative minute values.
Binance continues to own the displayed price OHLC candle.

## Aggregate Funding, OI weighted

This is the current estimated funding rate, not the last settled payment or the perpetual premium.
Each exchange supplies its current rate using its own funding calculation. Rates are polled every
60 seconds and normalized to an eight-hour equivalent. Each publisher tick combines those rates
with the latest fresh BTC open interest from the same venue:

`rate_8h = exchange_rate × 8 / exchange_funding_interval_hours`

`aggregate_rate_8h(t) = sum(rate_8h_i(t) × OI_i(t)) / sum(OI_i(t))`

Weights use BTC open interest, not 24-hour trading volume. A venue contributes only when both its
rate and OI are available: rates expire after three minutes, and OI uses the configured freshness
limit (120 seconds by default). Missing, stale, nonpositive, or future OI is excluded. Zero and
negative funding rates are valid. If no venue qualifies, the rate is unavailable.

Binance, Bybit, and OKX intervals come from funding metadata; Hyperliquid rates are hourly.
Binance's default is eight hours when its successful funding-info response contains no adjustment.

Each minute retains its last observed OI-weighted estimate. Later OI updates affect the current
minute, never previously completed minutes. Larger chart candles use their closing minute's
estimate, so historical candles are not reweighted using today's OI. Historical OI is not inferred
for periods before collection began.

Funding is drawn as bars: green for positive, red for negative, and neutral for zero. The axis shows
percent per eight hours and fits the visible range. Rates can move between settlements; an implied
estimate is not a promised settlement rate. Coverage remains in the data payload without a caption.

Sources: [Binance market data](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data),
[Bybit tickers](https://bybit-exchange.github.io/docs/v5/market/tickers),
[OKX funding](https://app.okx.com/docs-v5/en/#public-data-rest-api-get-funding-rate),
and [Hyperliquid funding](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/funding).

## Aggregate liquidations

Liquidations show two independent reported BTC perpetual quote-notional totals per chart candle:
**short liquidations extend upward in green** and **long liquidations extend downward in red**
from a centered zero baseline without a dotted midline. Both bars share the candle's horizontal position, so neither side is
cancelled out when both occur. Matching right-axis badges show each side's amount in dollars.
The direction identifies the liquidated position; stored amounts are always nonnegative.

Only USDT-margined BTC perpetual contracts are included; coin-margined/inverse contracts
(such as BTCUSD_PERP, BTCUSD, and BTC-USD-SWAP) are rejected by the symbol filters.
USD and USDT notionals are treated at parity. Larger timeframes sum longs and shorts separately.
Repeated live updates replace that minute's totals rather than adding them again. These are dollar
notionals, not counts of accounts or orders. Funding keeps its separate bar layout.

Binance `SELL` closing orders mean long liquidations and `BUY` means short liquidations. Bybit
reports position side: `Buy` means long and `Sell` means short. OKX uses `posSide`; for `net`
positions, `sell` closes longs and `buy` closes shorts. Unknown side values are rejected.

| Feed | Contract | Quote-notional calculation |
| --- | --- | --- |
| Binance force orders | BTCUSDT | executed quantity × average execution price |
| Bybit all liquidations | BTCUSDT | executed BTC size × reported bankruptcy price |
| OKX liquidation orders | BTC-USDT-SWAP | contract quantity × BTC contract size × reported liquidation price |

These are **reported, sampled totals**, not complete global liquidations. Binance publishes only the
latest liquidation per symbol per second; OKX explicitly does not provide all liquidations. Bybit's
all-liquidation stream is used instead of its deprecated sampled stream. Hyperliquid's standard
public trade feed does not identify liquidations, and its liquidation/user-fill subscriptions are
account-specific. It is excluded from these totals; adding market-wide Hyperliquid liquidations
requires a node/provider feed.

Coverage and partial-candle flags remain in the data payload without on-chart captions. Muted bars
indicate startup during a candle, a disconnected feed, or missing minute data. A healthy observed
minute with no events is zero; unobserved history is unavailable. Exact duplicate reports are filtered, and
late events within three minutes update their original event-time minute and are persisted again.
Events predating this collector run are excluded to avoid replaying saved history on restart.

Sources: [Binance liquidation stream](https://developers.binance.com/docs/derivatives/usds-margined-futures/websocket-market-streams/Liquidation-Order-Streams),
[Bybit all liquidations](https://bybit-exchange.github.io/docs/v5/websocket/public/all-liquidation),
[OKX liquidation orders](https://app.okx.com/docs-v5/en/#public-data-websocket-liquidation-orders-channel),
and [Hyperliquid subscriptions](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/subscriptions).

## Aggregate deviation bands

The anchored center and variance use each completed minute's closing per-venue price/OI snapshot:

`center = sum_over_minutes_and_venues(OI × price) / sum_over_minutes_and_venues(OI)`

`variance = sum(OI × price²) / sum(OI) - center²`

Live updates replace the forming minute's moments, so high message counts do not add weight.
Each minute is committed once. The outer bands use the configured standard-deviation multiplier;
inner bands sit halfway between the center and each outer band. The legacy wire field `vwap` now
holds this OI-weighted center. Independently anchored user-drawn VWAP overlays keep their separate
candle-volume definition.

CVD, liquidation totals, and total open interest remain sums, not weighted averages.

## Aggregate open-interest profile

The profile bins changes in aggregate BTC open interest at the contemporaneous OI-weighted
perpetual price. Contributor-set changes rebase the profile so venue freshness changes cannot create
false open-interest activity. The point of control and value area use absolute OI activity.

## Historical availability

Binance closed perpetual klines provide price history. Aggregate CVD, open interest,
deviation bands, implied funding, liquidations, and the profile begin where aggregate observations are available. Every completed
aggregate minute is persisted and restored on restart; a late startup snapshot is merged with live
updates instead of replacing them. Missing observations from before the multi-venue collector ran
remain unavailable rather than being reconstructed from OHLC candles or labelled as multi-venue.

The OI-weighting release starts a new aggregate history: `indicator_state.v4.json` and
`minute_metrics.v7.<session>.jsonl`. Older files remain on disk but are excluded because they
contain different weighting methods or venue sets. Aggregate CVD/band state starts fresh at this
upgrade; Binance price history remains available. Subsequent restarts restore the new state.
WebSocket schema 14 uses bits 0–3 for Binance, Bybit, OKX, and Hyperliquid. Rebuild/deploy backend
and frontend together, then reload existing browser tabs.

Long/short fields are additive to minute-history schema 7. Older total-only rows remain readable,
but their directional bars stay unavailable because their side cannot be reconstructed. New
observed minutes with no events have zero for both sides. Mixed old/new timeframe bars are partial.

The perpetual premium pane and its backend calculations have been removed, including rolling
spot VWAP aggregation, premium messages/metrics, and `spot_vwap_window_secs` configuration.
Remove that setting from custom configuration files. Older saved rows remain readable; their
premium fields are ignored. Funding still reads exchange-reported rates (including Binance's
`premiumIndex` endpoint); no local perpetual premium calculation is required.
