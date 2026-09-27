# Active indicators

The terminal displays five lower panes: open interest, combined CVD, perpetual premium, implied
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

Open interest is normalized to BTC before summing fresh perpetual-market observations. Venues with
stale or invalid observations are excluded. OI uses a longer freshness window than prices because
it is a slowly changing level feed; a quiet venue must not look like an instantaneous closure of all
its contracts. The pane displays the latest aggregate BTC value.

## Combined aggregate CVD

Each trade contributes signed quote notional:

`signed_notional = price × BTC quantity × (buyer initiated ? +1 : -1)`

The panel draws spot CVD in blue, perpetual CVD in red, and their sum in yellow on one shared,
zero-centered quote-notional scale. Both legs reset at the configured weekly session anchor.
The sum is unavailable when either leg is missing. Larger chart timeframes use closing cumulative
values, not a sum of cumulative minute values. Binance continues to own the displayed OHLC candle.

## Aggregate implied funding

This is the current estimated funding rate, not the last settled payment or the perpetual premium.
Each exchange supplies its current rate using its own funding calculation. The collector polls
those public estimates and 24-hour BTC perpetual base volumes every 60 seconds:

`rate_8h = exchange_rate × 8 / exchange_funding_interval_hours`

`aggregate_rate_8h = sum(rate_8h × volume_24h_btc) / sum(volume_24h_btc)`

Binance, Bybit, and OKX intervals come from contract/funding metadata; Hyperliquid
rates are hourly. Binance's documented default is eight hours when its successful funding-info
response contains no adjustment for BTCUSDT. Weights use BTC base volume consistently; OKX uses
`volCcy24h`, not contract counts.
Zero and negative rates are valid. Invalid observations and observations older than three minutes
are excluded. If no venue qualifies, the rate is unavailable.

The purple line displays percent per eight hours and the pane shows contributor coverage out of
four exchanges. Each chart candle uses the last minute's estimate; rates are not summed across time.
Rates can move between settlements, and the displayed estimate is not a promised settlement rate.

Sources: [Binance market data](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data),
[Bybit tickers](https://bybit-exchange.github.io/docs/v5/market/tickers),
[OKX funding](https://app.okx.com/docs-v5/en/#public-data-rest-api-get-funding-rate),
and [Hyperliquid funding](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/funding).

## Aggregate liquidations

Orange bars sum reported BTC perpetual liquidation quote notional for each chart candle, including
both long and short liquidations. USD and USDT notionals are treated at parity. Larger timeframes
sum minute totals; repeated live updates replace a minute's total rather than adding it again.

| Feed | Contract | Quote-notional calculation |
| --- | --- | --- |
| Binance force orders | BTCUSDT | executed quantity × average execution price |
| Bybit all liquidations | BTCUSDT | executed BTC size × reported bankruptcy price |
| OKX liquidation orders | BTC-USDT-SWAP | contract quantity × BTC contract size × reported liquidation price |

These are **reported, sampled totals**, not complete global liquidations. Binance publishes only the
latest liquidation per symbol per second; OKX explicitly does not provide all liquidations. Bybit's
all-liquidation stream is used instead of its deprecated sampled stream. Hyperliquid's standard
public trade feed does not identify liquidations, and its liquidation/user-fill subscriptions are
account-specific. It is excluded from these totals and labelled unavailable; adding market-wide
Hyperliquid liquidations requires a node/provider feed.

The pane shows coverage out of three supported feeds. Muted bars and a partial-candle label indicate
startup during a candle, a disconnected feed, or missing minute data. A healthy observed minute with
no events is zero; unobserved history is unavailable. Exact duplicate reports are filtered, and
late events within three minutes update their original event-time minute and are persisted again.
Events predating this collector run are excluded to avoid replaying saved history on restart.

Sources: [Binance liquidation stream](https://developers.binance.com/docs/derivatives/usds-margined-futures/websocket-market-streams/Liquidation-Order-Streams),
[Bybit all liquidations](https://bybit-exchange.github.io/docs/v5/websocket/public/all-liquidation),
[OKX liquidation orders](https://app.okx.com/docs-v5/en/#public-data-websocket-liquidation-orders-channel),
and [Hyperliquid subscriptions](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/subscriptions).

## Aggregate perpetual premium

The spot reference is a trailing volume-weighted price across fresh spot trades. Each venue's
perpetual basis is weighted by that venue's fresh BTC open interest. The transmitted value is:

`basis_bps = (OI-weighted perpetual price / spot VWAP - 1) × 10,000`

The chart converts basis points to percent. A positive value means perpetuals trade above spot and
is drawn upward in red. A negative value means perpetuals trade below spot and is drawn downward in
green. The visible scale uses the actual high and low, so zero is not forced to the center.

## Aggregate deviation bands

Anchored VWAP and variance use quote-notional-weighted perpetual trades from all supported venues.
Only completed minute moments enter the displayed bands. The outer bands use the configured
multiplier and the inner bands sit halfway between VWAP and each outer band.

## Aggregate open-interest profile

The profile bins changes in aggregate BTC open interest at the contemporaneous OI-weighted
perpetual price. Contributor-set changes rebase the profile so venue freshness changes cannot create
false open-interest activity. The point of control and value area use absolute OI activity.

## Historical availability

Binance closed perpetual klines provide price history. Aggregate CVD, premium, open interest,
deviation bands, implied funding, liquidations, and the profile begin where aggregate observations are available. Every completed
aggregate minute is persisted and restored on restart; a late startup snapshot is merged with live
updates instead of replacing them. Missing observations from before the multi-venue collector ran
remain unavailable rather than being reconstructed from OHLC candles or labelled as multi-venue.

The four-exchange release starts a new aggregate history: `indicator_state.v3.json` and
`minute_metrics.v6.<session>.jsonl`. Older aggregate files are retained on disk but not loaded,
because their cumulative totals contain contributions from exchanges outside the selected set.
CVD and deviation bands start fresh at deployment; Binance price history is still available.
Subsequent restarts restore the new four-exchange state normally. WebSocket schema 12 defines
bits 0–3 as Binance, Bybit, OKX, and Hyperliquid; rebuild/deploy backend and frontend together,
then reload existing browser tabs. Custom configs must remove obsolete exchange URL settings.
