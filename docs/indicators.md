# Active indicators

The terminal displays three lower panes: combined open interest/CVD,
Premium Index, and Funding Rate (top to bottom). Funding, premium, and trade-based indicators cover Binance, Bybit, OKX,
and Hyperliquid when fresh data is available. Liquidations use the three public feeds listed
below. Price-chart overlays remain available.

| Exchange | Spot | Perpetual / OI / premium | Public liquidations |
| --- | --- | --- | --- |
| Binance | BTCUSDT | BTCUSDT | Force orders (sampled) |
| Bybit | BTCUSDT | BTCUSDT linear | All-liquidation feed |
| OKX | BTC-USDT | BTC-USDT-SWAP | Liquidation orders (sampled) |
| Hyperliquid | UBTC/USDC, discovered from spot metadata | BTC | Unavailable without a node/provider |

Spot and perpetual quote notionals treat USD, USDC, and USDT at parity.

The Open Interest, funding, and premium panes use white `#FFFFFF` traces, one physical pixel wide. Their current-value boxes
match the chart blue `#1E3A8A`, with solid outlines, 45% opacity fills, and white text. Premium uses a red/cyan gradient fill.
The CVD background uses blood red `#D02030` above z=+1 and cyan `#2596BE` below z=-1;
values within +/-1 are transparent. Its opacity rule is separate from the funding/premium fills.

The fixed monochrome candle style uses filled white `#FFFFFF` bodies for closes above the open,
filled gray `#808080` bodies for closes below the open, and matching one-physical-pixel wicks.
Equal open/close candles have a thin white horizontal body. Candle colors are not configurable.
The compact header shows the BTC logo and a full 24-hour session bar that scales to the available width.

## Aggregate open interest

Open interest is normalized to the selected base asset (BTC or ENA). OI observations are accepted only when Binance, Bybit, OKX,
and Hyperliquid all have fresh, valid OI. A venue timeout is missing coverage, not a contraction in
open interest. Partial-venue totals remain available internally for diagnostics and other independently
weighted indicators, but never enter OI candle highs/lows. OI uses a longer freshness window than prices.

The combined pane has the same height as funding and premium and draws a thin white OI line
over the CVD background. The trace is one physical pixel wide at any display density, matching
Funding Rate. It connects each chart interval's last available verified OI value and breaks at
missing or unverified observations. The axis and cursor show raw base-asset OI and fit the visible
closing values, not intrabar highs/lows. A flat series receives a small axis padding.

Underlying OHLC data remains collected and validated: each minute's first complete-coverage
observation opens its stored OI candle, and subsequent complete observations update it. Incomplete
samples are skipped; a minute with no complete sample is unavailable. Larger timeframes retain
first open, highest high, lowest low, and last available close; the line uses only that close.
This display change does not alter OI coverage rules, persistence, aggregation, or the CVD background.

Live `oi.ohlc` and persisted `open_interest_ohlc` carry `coverage_complete: true` to identify this
sampling rule (it does not imply uninterrupted coverage throughout the minute). Legacy OI without
this marker is hidden because its extrema may include changing venue sets. Saved files are retained,
and other historical indicators remain available. Deploy frontend/backend together; new verified OI
history accumulates after restart.

## Aggregate CVD

Each trade contributes signed quote notional:

`signed_notional = price × base quantity × (buyer initiated ? +1 : -1)`

The Open Interest background uses cumulative perpetual CVD minus cumulative spot CVD.
The sources remain the four-venue aggregate; quote currencies are treated at parity.
This keeps the underlying imbalance from **Perp Imbalance Meter** on page 4 of
[`pecker_dashboard.pdf`](../backend/pecker_dashboard.pdf), but replaces its min/max-midpoint
normalization with a rolling distribution centered on the mean:

- Sum aligned minute deltas into the selected chart timeframe, then accumulate perp and spot CVD.
- At each candle, calculate `D = cumulativePerpDelta - cumulativeSpotDelta`.
- Calculate the mean and population standard deviation of finite D observations in the trailing
  1,440 candle slots, including the current candle.
- Calculate `meanD = sum(D) / n` and `stdD = sqrt(sum((D - meanD)^2) / n)`
  over the finite observations, using population variance (`n`, not `n - 1`).
- Calculate `z = (D - meanD) / stdD`.
- Use that actual z-score as the display score, without dividing by a window maximum.
- Positive scores use blood red `#d02030`, negative scores use cyan `#2596be`.
- Calculate `strength = max(0, abs(z) - 1)` and
  `opacity = 0.5 × strength / (1 + strength)`.

The entire +/-1 region is transparent. Beyond it, opacity rises smoothly: |z|=1.5 gives
about 16.7%, |z|=2 gives 25%, |z|=3 gives 33.3%, and |z|=5 gives 40%. Both signs use
the same opacity curve. Opacity approaches
50% without a hard z-score cap. At candle centers, the same z-score always receives the same brightness;
there is no second normalization against window extremes. An outlier can still affect the
rolling mean and standard deviation. These are descriptive deviations, not probabilities
or reversal signals. A persistent trend can still produce a long stretch of one color;
equal red/cyan frequency is not guaranteed. Positive means above the recent mean, not
necessarily positive raw D. This display rule does not change coverage handling or lookback.

The 1,440-candle count applies to every timeframe: one day at 1m, five days at 5m, fifteen days
at 15m, thirty days at 30m, sixty days at 1h, 240 days at 4h, and 1,440 days at 1d,
subject to available retained history. These are candle counts, not a fixed five-day horizon;
absent time intervals do not create synthetic candles.
Only the distribution window rolls; cumulative CVD does not reset at calendar boundaries and
is not replaced with a rolling sum. An arbitrary starting offset cancels from the scores.
Single-observation or flat windows produce zero z-score and transparent background. Missing
pairs remain unavailable, count toward candle-slot expiry, and do not contribute statistics.
Partial history is usable immediately without a warmup label. Live updates replace absolute
minute deltas rather than adding them twice.

Each candle retains the score from its own trailing window. Future observations, panning, and
zooming never rescale earlier colors. Historical input corrections can legitimately change them.
The chart displays fourteen days while its store retains nineteen days plus five minutes of
context. Scores are calculated on the full timeframe-aggregated history before clipping hidden
warmup candles. Higher timeframes may have fewer than 1,440 observations available.
Snapshots include `meanD`, `stdD`, `zScore`, display `score` (equal to `zScore`), `windowCount`,
`sampleCount`, and `partial`. Missing pairs never count as valid samples; an incomplete candle
makes its containing window partial. Archive reconstruction conservatively retains its partial
coverage flag even when required feeds are present. Price history alone cannot complete CVD warmup.

The full-height background blends mapped colors between candle centers, preserving the exact
color at each center. Explicit stops at interpolated z=-1 and z=+1 keep the entire neutral
region black, including same-sign transitions into it. Sign changes never blend through purple.
The first and latest observations hold their colors to their outer half-candle edges. Missing
observations remain blank and are not blended across. This adds no EMA or score delay.
The PDF describes a horizontal meter using Bybit perpetuals and Bitstamp spot; these feeds,
z-score scaling, and background appearance are deliberate adaptations, not an exact replica.

The implementation lives in [`rollingCvd.js`](../frontend/src/lib/indicators/rollingCvd.js);
[`CvdBackground.js`](../frontend/src/lib/chart/renderers/CvdBackground.js) handles drawing.
Calculation, missing-data, correction, opacity, and gradient-threshold checks are in
[`rollingCvd.test.js`](../frontend/tests/rollingCvd.test.js),
[`marketDataStore.test.js`](../frontend/tests/marketDataStore.test.js), and
[`cvdBackground.test.js`](../frontend/tests/cvdBackground.test.js).

`trade_delta` carries aligned perp/spot quote deltas in live messages and persisted minute rows.
Legacy rows without these deltas remain unavailable; weekly cumulative totals are not guessed
into candle deltas. The first observed minute after startup or a gap remains partial. Legacy
weekly CVD counters remain on the wire for compatibility but are not used by this background.

## Aggregate Premium Index, OI weighted

The middle pane shows the spread between each perpetual's own mark and
index prices. The stored value is a fraction; the chart and cursor display percent:

`premium_i = mark_price_i / index_price_i - 1`

`aggregate_premium = sum(premium_i × single_sided_base_OI_i) / sum(single_sided_base_OI_i)`

Weights use BTC for BTCUSDT and ENA for ENAUSDT. The existing Bybit `openInterest` input
and archive `sum_open_interest` count both sides, so premium weighting divides that venue's
OI by two. This adjustment is local to premium weighting; it does not alter the existing OI pane.
No cross-exchange dollar prices are divided together. USDT/USDC/USD percentage spreads are
aggregated without a separate stablecoin conversion.

Live price pairs are polled every five seconds from public exchange APIs:

| Venue | Mark | Index/reference | Source |
| --- | --- | --- | --- |
| Binance | `markPrice` | `indexPrice` | `/fapi/v1/premiumIndex`, matching symbol and exchange `time` |
| Bybit | `markPrice` | `indexPrice` | Linear `/v5/market/tickers`, matching symbol and response `time` |
| OKX | `markPx` | `idxPx` | Concurrent `/api/v5/public/mark-price` for the swap and `/api/v5/market/index-tickers` for its underlying |
| Hyperliquid | `markPx` | `oraclePx` | `metaAndAssetCtxs`, mapped by universe name |

Both prices must be positive and finite, at most 60 seconds old, and at most five seconds apart.
Future timestamps are excluded. Hyperliquid provides no context timestamp, so both fields use
the local request-start time conservatively. OI must also pass the existing collector freshness
check (120 seconds by default). A minute averages valid aggregate observations in twelve
five-second slots, matching the price polling cadence. Publisher updates replace the forming slot
rather than counting repeated updates as additional samples. Each observation uses the OI weights
available at that time; closed minutes are not reweighted using new OI. Missing slots do not count
as zero. A minute with no valid observations is unavailable.

Larger candles combine minute averages weighted by their valid sample counts:
`candle_mean = sum(minute_mean × minute_samples) / sum(minute_samples)`.
This also applies while the current minute/candle is forming. Missing minutes leave a partial
average of the available observations and break continuity; they are not forward-filled or
counted as zero. No moving average across neighboring candles is applied.

The white, one-physical-pixel trace and zero-baseline gradient retain the prior pane's layout.
**Mark above index is positive/red (`#d02030`); index above mark is negative/cyan (`#2596be`).**
The fill fades quadratically from 50% opacity at zero to transparent at each visible extreme.
The pane title is “Premium Index”; contributor coverage remains in the data payload. Missing observations,
missing candle intervals, and contributor changes break both line and fill. Coverage changes within
a minute or larger candle also break its incoming segment. This exposes changes in composition
without rebasing the measured premium.

`premium_index` is the minute mean and `premium_samples` its valid sample count (1–12).
These fields, `premium_venues`, `premium_components`, and `premium_coverage_changed` are additive
to derivative updates and persisted minutes. Venue bits identify all contributors used in the mean.
Components describe the **last valid observation**, not the mean: ordered Binance, Bybit, OKX,
Hyperliquid, each stores its price pair, timestamps, premium, and normalized OI weight.
Funding is displayed independently in the bottom pane and never supplies premium history. Old persisted rows remain readable; closing-only premium values
without a sample count are hidden until reconstruction can replace them with averages.

Historical reconstruction uses actual paired `mark_price`/`index_price` archive rows, independently
of whether funding exists, and available historical OI (Binance's five-minute samples, up to two
minutes old for other venues). Binance, Bybit and Hyperliquid archives support these pairs; the
current OKX archive lacks index prices, so it cannot contribute to reconstructed premium.
Reconstruction walks five-second slots using only price/OI samples available by each slot's end,
with the same averaging rule as live collection. Missing pairs remain gaps. Cache v4 refreshes
mark-price and OI summaries to retain intraminute samples; trade and liquidation caches are reused.
Saved live averages are preserved. Older closing-only minutes are upgraded when archive inputs exist.

Sources: [Binance mark/index](https://developers.binance.com/docs/derivatives/usds-margined-futures/market-data/rest-api/Mark-Price),
[Bybit tickers](https://bybit-exchange.github.io/docs/v5/market/tickers),
[Bybit OI units](https://bybit-exchange.github.io/docs/v5/market/open-interest),
[OKX public data](https://www.okx.com/docs-v5/en/#public-data-rest-api-get-mark-price),
[Hyperliquid contexts](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint/perpetuals),
and [archive field mappings](https://www.cryptohftdata.com/docs/wire-format-okx-futures).

## Aggregate Funding, OI weighted

This is the current estimated funding rate, not the last settled payment or the perpetual premium.
Each exchange supplies its current rate using its own funding calculation. Rates are polled every
60 seconds and normalized to an eight-hour equivalent. Each publisher tick combines those rates
with the latest fresh base-asset open interest from the same venue:

`rate_8h = exchange_rate × 8 / exchange_funding_interval_hours`

`aggregate_rate_8h(t) = sum(rate_8h_i(t) × OI_i(t)) / sum(OI_i(t))`

Weights use base-asset open interest, not 24-hour trading volume. A venue contributes only when both its
rate and OI are available: rates expire after three minutes, and OI uses the configured freshness
limit (120 seconds by default). Missing, stale, nonpositive, or future OI is excluded. Zero and
negative funding rates are valid. If no venue qualifies, the rate is unavailable.

Binance, Bybit, and OKX intervals come from funding metadata; Hyperliquid rates are hourly.
Binance's default is eight hours when its successful funding-info response contains no adjustment.

Each minute retains its last observed OI-weighted estimate. Later OI updates affect the current
minute, never previously completed minutes. Larger chart candles use their closing minute's
estimate, so historical candles are not reweighted using today's OI. Historical estimates use archived funding rates and contemporaneous OI when available.

The bottom pane shows Funding Rate. Positive values shade cyan and negative values shade red.
Funding is drawn as a one-physical-pixel white line. A muted cyan/red gradient fills only
between the line and zero, reaching 50% opacity
at zero and fading quadratically to transparent at each side's visible extreme (12.5% opacity halfway
from zero to the extreme). Each side scales independently as the visible range changes. Missing observations break both
the fill and trace. The axis shows percent per eight hours and includes zero in the visible range
so the fill always has a true baseline. Rates can move between settlements; an implied
estimate is not a promised settlement rate. Coverage remains in the data payload without a caption.

Sources: [Binance market data](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data),
[Bybit tickers](https://bybit-exchange.github.io/docs/v5/market/tickers),
[OKX funding](https://app.okx.com/docs-v5/en/#public-data-rest-api-get-funding-rate),
and [Hyperliquid funding](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/funding).

## Retained trade counts

Trade counts remain in minute history and live payloads, but there is no tape-speed chart pane.
They retain their original source-specific counting and archive validation rules.

## Retained liquidation data

Liquidation collection and historical fields remain available internally, but no longer have a
chart pane. Long and short quote-notional totals are retained separately.

Only the selected market’s supported linear perpetual contracts are included; coin-margined/inverse contracts
(such as BTCUSD_PERP, BTCUSD, and BTC-USD-SWAP) are rejected by the symbol filters.
USD and USDT notionals are treated at parity. Larger timeframes sum longs and shorts separately.
Repeated live updates replace that minute's totals rather than adding them again. These are dollar
notionals, not counts of accounts or orders. Funding is displayed in the bottom pane; Premium Index is in the middle.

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

Coverage and partial-candle flags remain in the data payload and indicate startup during a candle,
a disconnected feed, or missing minute data. A healthy observed
minute with no events is zero; unobserved history is unavailable. Exact duplicate reports are filtered, and
late events within three minutes update their original event-time minute and are persisted again.
Events predating this collector run are excluded to avoid replaying saved history on restart.

Sources: [Binance liquidation stream](https://developers.binance.com/docs/derivatives/usds-margined-futures/websocket-market-streams/Liquidation-Order-Streams),
[Bybit all liquidations](https://bybit-exchange.github.io/docs/v5/websocket/public/all-liquidation),
[OKX liquidation orders](https://app.okx.com/docs-v5/en/#public-data-websocket-liquidation-orders-channel),
and [Hyperliquid subscriptions](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/websocket/subscriptions).

## Rolling Deviation Bands

Chart settings offers **Rolling Deviation Bands**, calculated in the frontend over the latest
**1,440 candles on the selected timeframe**, including the forming candle.

`typical_price = (high + low + close) / 3`

`VWAP = sum(volume × typical_price) / sum(volume)`

`variance = sum(volume × (typical_price - VWAP)²) / sum(volume)`

Volume is Binance perpetual quote notional. The weighted population variance uses stable Welford
summaries. Outer bands are VWAP ± 2.5σ; inner bands are VWAP ± 1.25σ. The bands are dashed gray,
with a guide showing signed percentages from VWAP. Each new candle replaces the oldest;
calendar boundaries do not reset the window. Live replacements update the forming candle without
adding another observation. Older price/volume corrections rebuild dependent results.

The retired calendar Deviation Bands option and its CVD-record anchored overlay have been removed.
The backend no longer calculates or publishes legacy OI-weighted bands. Rolling bands depend only
on candle OHLCV; the OI profile continues to use its own aggregate OI and price observations.

The rolling legend shows the available candle count out of 1,440. Until that count is reached,
bands use the available history; a full count with incomplete candle inputs is marked `partial`.
The window counts available aggregated candles. With continuous data, 1,440 candles span five
days on 5m, fifteen days on 15m, and sixty days on 1h. The price download and minute buffers retain
**nineteen days plus five minutes**: fourteen displayed days, five days of hidden 5m warmup,
and a bucket of padding for minute/5m alignment. Rolling moments consume the hidden prefix
before any candle is supplied to the chart. Thus every displayed 5m candle has a full window
once the price download is complete and inputs are available. The hidden prefix never becomes
an anchor or extends the displayed chart; indicator display still uses the
fourteen-day range. Price corrections in the hidden prefix rebuild the displayed rolling bands.
The same hidden prices also help other timeframes, but do not guarantee a fully warmed window
for every displayed 15m or higher-timeframe candle. Changing timeframe recalculates the window
from that timeframe's candles. Gray bands can display during warmup,
but colored anchor records require a full window of valid, positive-volume candles with no
partial inputs. The separate anchor legend displays the warmup count or incomplete-history state.

### Sequential anchored VWAPs

Rolling Deviation Bands calculates one active red VWAP and one active cyan VWAP on the selected
timeframe. Restarts use the outer gray bands and the previous same-color VWAP; percentage-distance
records no longer trigger anchors. The gray bands keep their 1,440-candle window and ±2.5 standard
deviation outer bounds.

- Red: the candle's high must be strictly above its outer upper band and the previous red VWAP.
- Cyan: the candle's low must be strictly below its outer lower band and the previous cyan VWAP.

Wicks count even when the open and close are inside the bands. Touching a boundary is insufficient.
Each candle uses its own fully warmed band snapshot. Missing, partial, nonfinite, or insufficient
bands cannot seed or restart anchors; existing lines still accumulate valid prices and volume.
Zero-width mature bands are valid. Initial anchors still seed on the first valid positive-volume
candle with mature bands and reseed after data gaps.

Consecutive candles outside the same outer band form one group, including non-record candles.
Red retains the highest-high candle; cyan retains the lowest-low candle. Ties retain the earlier
candle. A new extreme moves the group's single anchor and circle. When the initial seed candle is
already outside, its seed follows the group's extreme. The two colors operate independently.

The previous VWAP continues accumulating through the group as a separate baseline. Compare each
new extreme with that old line at the candidate candle, including its source and volume, before
resetting. An extreme on the wrong side of that reference cannot create a replacement. Less-extreme
candles neither replace an existing group anchor nor split the group. Returning inside the band,
or losing usable band data, ends the group.

Line formulas stay the same: `mid = (high + low) / 2`; red uses `(high + mid) / 2`, cyan uses
`(mid + low) / 2`, weighted by the existing quote-volume convention. The extreme selects the anchor
candle, not the line's initial price. The retained anchor candle belongs exclusively to the new
segment. Its predecessor extends to the candle before it, with volumes recalculated from retained
anchors. Same-color lines never overlap. Invalid OHLC, placeholders, or zero volume break paths.

Lines and circles normally require at least 72 candles. A shorter active line is visible if its
anchor is outside the relevant band and has the highest high (red) or lowest low (cyan) across
loaded usable, fully warmed history. This exception now uses wick prices to match anchor selection.
Completed segments still need 72 candles; hidden segments continue calculating.

Circles sit 7 CSS pixels outside the anchor wick. A developing group's circle stays hollow even
if its extreme candle has closed; it fills only after the candle ending the group closes. Live
wick/band corrections can withdraw provisional anchors. Existing colors and line opacity remain.
The legend reads **Anchored VWAP · outer-band extremes**.

Hidden price history supplies 5m warmup before the fourteen displayed days; hidden candles cannot
set anchors or global extremes. Insufficient history keeps the existing warming-up label. Prefix
replay (`barCount`) only uses available candles. A developing group can move its anchor and redraw
its predecessor; reaching 72 candles can reveal an entire segment. Backtests must replay prefixes
and respect provisional markers rather than assuming final anchors were known earlier.

### Improving signal quality: research priorities

Live price/high/low changes necessarily allow provisional signals to change. This is the same
realtime-versus-historical distinction described in [TradingView's repainting documentation](https://www.tradingview.com/pine-script-docs/concepts/repainting/).
No intrabar hit rate can be reconstructed faithfully from final candle OHLC alone.

The following are hypotheses to evaluate, not additional filters silently enabled in the chart:

1. **Order-flow reversal after extension.** Compare the existing normalized perp-minus-spot regime
   with fresh, complete-coverage spot/perp signed-flow changes. Test whether failing aggression or
   divergence improves rejection quality; an above-mean CVD z-score alone does not prove selling.
2. **Trend context.** Compare reversal setups in flat versus strongly sloping rolling VWAP regimes,
   using only prior observed values. Test a separate trend-following VWAP retest rule rather than
   assuming every outer-band touch should reverse. Report the rejected opportunities as well as wins.
3. **Participation and execution.** Evaluate complete-coverage BTC OI changes, tape activity, spread,
   and available depth as separate additions. OI is not directional by itself. Missing venues must
   remain missing, never interpreted as a sudden exit of positions.

Record the actual intrabar first-seen, withdrawn, and confirmed events with observation timestamps,
price, band/flow inputs and coverage before evaluating preview survival. Use longer synchronized
price/volume, spot/perp delta and verified OI history spanning several market regimes. The local
legacy minute archives do not establish the live preview's intrabar path or modern flow coverage.
Partial rolling-window history must be labelled and evaluated separately.

Compare the current outer-band wick-extreme anchor rule, earlier anchor rules, and each proposed addition
one at a time on chronological held-out periods. Measure signal frequency, withdrawals, time to
confirmation, favorable/adverse excursion and net expectancy after realistic fees/slippage;
define entries/exits and act only after an observation was available. A VWAP restart alone is not an entry rule.
Follow [the validation design](automated-trading/03-backtesting-and-validation.md) before claiming
trading accuracy. Repeatedly selecting the best-looking historical variant risks
[backtest overfitting](https://www.davidhbailey.com/dhbpapers/backtest-prob.pdf).

CVD, liquidation totals, and total open interest remain sums, not weighted averages.

## Aggregate open-interest profile

The profile bins changes in aggregate BTC open interest at the contemporaneous OI-weighted
perpetual price. Contributor-set changes rebase the profile so venue freshness changes cannot create
false open-interest activity. The point of control and value area use absolute OI activity.

## Historical availability

Opening a chart enables collection and historical downloads for that selected market only.
About nineteen days of price candles are restored without delaying live collection. Five days plus one 5m alignment bucket are hidden warmup context for the displayed
fourteen-day chart. The backend snapshot and frontend canonical minute store retain that whole
range. Spot/perpetual trade-flow backfill uses the same nineteen-day-plus-five-minute range,
rounded outward to whole archive hours, so hidden CVD context is restored as well. Other
indicator archives (OI, funding, liquidations) remain limited to fourteen days. `data_management.enable_indicator_backfill` defaults to `true`, including when an old
configuration omits the setting. Set it to `false` to collect locally only.

| Indicator | Historical input |
| --- | --- |
| Price / candle-volume overlays | Binance closed perpetual candles |
| CVD background | Binance spot/perp candle taker-buy quote volume (`2 × buy − total`); individual Bybit, OKX, and Hyperliquid spot/perp trades |
| OI line | Binance five-minute OI and archived Bybit, OKX, Hyperliquid OI observations, normalized to the selected base asset |
| Mark–index premium | Archived paired prices weighted by historical base OI; OKX excluded where index prices are absent |
| OI profile | Changes between consecutive valid closing-minute aggregate OI observations, placed at the contemporaneous OI-weighted price |
| Liquidations | Archived Binance, Bybit and OKX reported events, including long/short direction |

The remaining inputs come from [CryptoHFTData's public hourly archives](https://www.cryptohftdata.com/docs).
No API key or Python installation is required. Files publish approximately 15 minutes after an
hour closes, so a fresh installation can initially have a gap between archived and live data.
The worker retries missing and newly published hours every 15 minutes. It processes newer hours
first, progressively refreshes the chart, and limits requests to at most 50/minute. Downloading a
fourteen displayed days plus the hidden trade-flow warmup involves thousands of requests and can take several hours depending on network
speed and archive availability.
Restarting reuses the summaries in `<data_dir>/indicator-backfill-v1`; raw archive trades are not
retained. Old cache hours expire as the extended CVD retention window advances. Already cached trade-flow
hours are reused; older OI, funding and liquidation files are not required for CVD reconstruction.

Validation checks instrument names, timestamp units and bounds, finite positive prices/sizes,
aggressor sides, duplicate/conflicting trade IDs, OKX contract units against its instrument
metadata, BTC price ranges against Binance candles, and Binance minute quote-volume consistency.
Earlier-hour trade replays are excluded. Out-of-order OI is not moved to arrival time or carried
indefinitely. Funding uses observation time (including the older OKX timestamp correction) and
only normalizes a non-Hyperliquid rate when adjacent observed settlement transitions establish its
period. Hyperliquid funding is hourly. Archive files and decoded row counts have size limits.
Downloads time out, honor rate-limit backoff, and retry without stopping live collection.
After eight consecutive download or validation failures from one archive feed, that feed pauses
until the next pass while other feeds continue. HTTP 404 means the provider has no file for that
hour; it leaves a gap, does not count toward this cutoff, and is checked again on a later pass.
This allows older liquidation archives to load even after consecutive missing hours. Local hours
with CVD but no trade counts remain eligible for backfill; a recorded count of zero is valid data.

Each metric is merged separately: recorded local CVD/OI take precedence, and archive
derivatives never replace locally recorded minutes. Repeated imports replace their previous
contribution rather than adding it again. Rolling bands and anchored VWAPs are recalculated from candle OHLCV in the frontend;
legacy calendar-band moments are not active indicator inputs. Historical
profile bins are separate from live bins and are replaced on refresh.

These checks detect common corruption and coverage problems; they cannot prove an archive has
every trade. CVD requires all eight source files for a reconstructed minute and uses available paired history
immediately, with no warm-up label. Archive deltas retain `complete=false` because collector
continuity is unverified. OI is a closing-minute, as-of sample: Binance values can be up to five
minutes old, other venues up to two minutes old, and all four must qualify. Its historical OHLC is
a single sampled level, not true intraminute extrema. The sampled historical OI profile cannot
reproduce every change captured by the live feed; gaps rebase it instead of creating false activity.
Liquidations remain marked partial because public feeds are sampled and archive continuity is
unknown. Missing liquidation files do not certify zero; a zero is emitted only when all three
hourly files exist. Delayed OKX events in later arrival-hour files are assigned to their event
minute and deduplicated. The newest hours may still lack late arrivals.

See the provider's [known gaps and corrections](https://www.cryptohftdata.com/docs/data-gaps-and-corrections).
Logs warn on failed downloads or rejected data. Missing files appear individually at debug level
and as a `missing_archives` count in the end-of-pass info log; an hour's progress message means
available files loaded, not that every source was present. `/health/detailed` also reports archive-pass
status, cached file counts, missing archives, failed requests, and live per-venue feed freshness.
The backfill status remains degraded when a pass has missing archives. Prometheus exposes
`indicator_backfill_cached_files`, `indicator_backfill_cvd_minutes`,
`indicator_backfill_missing_archives_total` (404 responses), and `indicator_backfill_failures_total`
(download/validation failures). The optional network integration check is:

```sh
cargo test -p backend live_archive_smoke -- --ignored --nocapture
```

The earlier OI-weighting release introduced a new aggregate history: `indicator_state.v4.json` and
`minute_metrics.v7.<session>.jsonl`. Older files remain on disk but are excluded because they
contain different weighting methods or venue sets. Aggregate CVD state starts fresh at this
upgrade; Binance price history remains available. Subsequent restarts restore the new state.
WebSocket schema 14 uses bits 0–3 for Binance, Bybit, OKX, and Hyperliquid. Rebuild/deploy backend
and frontend together, then reload existing browser tabs.

Retired `bands`, `band_moment`, and checkpoint band fields are ignored when reading existing
schema 7 minute rows and schema 4 indicator checkpoints. Saved price, CVD, OI, and derivative
history remains readable. New rows/checkpoints omit those fields, and there is no `bands`
WebSocket update. Remove `trading.deviation_band_multiplier` from custom configuration files;
all shipped configurations have been updated. Rolling bands retain their 2.5 multiplier.

Long/short fields are additive to minute-history schema 7. Older total-only rows remain readable,
but their directional values stay unavailable because their side cannot be reconstructed. New
observed minutes with no events have zero for both sides. Mixed old/new timeframe bars are partial.

The earlier spot-VWAP premium calculation and `spot_vwap_window_secs` configuration were removed.
Remove that setting from custom configuration files. Its older top-level `premium` records remain
readable but are ignored. The current Premium Index uses the mark/index definition above and stores
its observations under `derivatives`; it does not reuse those earlier spot-VWAP records.


## Supported markets and units

BTCUSDT and ENAUSDT (Ethena protocol) use the same chart and reconstruction pipeline. Each has
independent collectors, minute history, cumulative checkpoints and archive cache. BTC retains the
original data directory; ENA lives under `<data_dir>/markets/ENAUSDT/`. Neither market reads the
other's saved files. Both collect while the browser views either coin.

| Venue | BTC spot / perpetual | ENA spot / perpetual |
| --- | --- | --- |
| Binance | BTCUSDT / BTCUSDT | ENAUSDT / ENAUSDT |
| Bybit | BTCUSDT / BTCUSDT | ENAUSDT / ENAUSDT |
| OKX | BTC-USDT / BTC-USDT-SWAP | ENA-USDT / ENA-USDT-SWAP |
| Hyperliquid | UBTC/USDC / BTC | UENA/USDC / ENA |

The displayed ENA/USDT perpetual candles come from Binance. UENA is Hyperliquid's Unit Ethena
spot representation, used only for its spot-flow contribution; it is not the displayed perpetual.
Live spot identifiers are discovered by exact token name from Hyperliquid metadata, never by
substring (which could confuse UENA with HYENA). The archive uses `UENA_USDC` for that spot feed.
See [Hyperliquid's Ethereum deposit documentation](https://hyperliquid.gitbook.io/hyperliquid-docs/support/faq/deposit-or-transfer-issues-missing-lost/deposited-via-ethereum-network)
and [Unit's ENA integration announcements](https://t.me/s/hyperunit).

Open interest and trade quantities use the selected base asset, while CVD and liquidations remain
quote notionals. OKX contract units are verified separately for each market (currently 10 ENA per
ENA swap contract). The ENA OI profile uses $0.0001 bins and price labels use five decimals. Raw
trade prices retain BTC's existing integer scale of 100 and use 100,000 for ENA; quantities retain
the scale of 100,000,000. Market-specific raw-trade API responses use those corresponding scales.

Both markets request the same historical window and data types. Coverage depends on the archives
and observed trades; absent ENA files or sparse spot observations remain unavailable rather than
being filled with Bitcoin data or assumed zeros. The anonymous archive request throttle and
Binance aggregate-trade throttle are shared across market workers. The extra collection increases
CPU, memory, bandwidth and disk use, including on the Pi.

Per-market status is available at `/api/markets/ENAUSDT/status` and detailed health at
`/markets/ENAUSDT/health/detailed` (replace ENAUSDT with BTCUSDT for Bitcoin). Indicator metrics
include a `symbol` label, and the OI metric is `aggregate_open_interest_base`. Backfill progress
logs identify their symbol. `/api/status` and `/health/detailed` retain the configured default market.
