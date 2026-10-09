# Active indicators

The terminal displays three lower panes: combined open interest/CVD,
tape speed, and funding (top to bottom). Funding and trade-based indicators cover Binance, Bybit, OKX,
and Hyperliquid when fresh data is available. Liquidations use the three public feeds listed
below. Price-chart overlays remain available.

| Exchange | Spot | Perpetual / OI / implied funding | Public liquidations |
| --- | --- | --- | --- |
| Binance | BTCUSDT | BTCUSDT | Force orders (sampled) |
| Bybit | BTCUSDT | BTCUSDT linear | All-liquidation feed |
| OKX | BTC-USDT | BTC-USDT-SWAP | Liquidation orders (sampled) |
| Hyperliquid | UBTC/USDC, discovered from spot metadata | BTC | Unavailable without a node/provider |

Spot and perpetual quote notionals treat USD, USDC, and USDT at parity.

The OI, tape-speed, and funding panes use white `#FFFFFF` traces. Their current-value boxes
match the chart blue `#1E3A8A`, with solid outlines, 45% opacity fills, and white text. Funding retains its muted cyan/red gradient fill.
The CVD background uses blood red `#D02030` / cyan `#2596BE` for positive / negative scores.

The fixed monochrome candle style uses filled white `#FFFFFF` bodies for closes above the open,
filled gray `#808080` bodies for closes below the open, and matching one-physical-pixel wicks.
Equal open/close candles have a thin white horizontal body. Candle colors are not configurable.
The compact header shows the BTC logo and a full 24-hour session bar that scales to the available width.

## Aggregate open interest

Open interest is normalized to BTC. OI candles accept a sample only when Binance, Bybit, OKX,
and Hyperliquid all have fresh, valid OI. A venue timeout is missing coverage, not a contraction in
open interest. Partial-venue totals remain available internally for diagnostics and other independently
weighted indicators, but never enter OI candle highs/lows. OI uses a longer freshness window than prices.

The combined pane has the same height as tape speed and funding and draws the closing aggregate
OI as a one-pixel white line over the red or blue background. The axis and cursor show raw BTC OI and fit the
visible line values. Each minute's first complete-coverage observation opens the underlying OI
candle; subsequent complete observations update it. Incomplete samples are skipped; a minute
with no complete sample is unavailable. Larger timeframes use the last verified OI observation.

Live `oi.ohlc` and persisted `open_interest_ohlc` carry `coverage_complete: true` to identify this
sampling rule (it does not imply uninterrupted coverage throughout the minute). Legacy OI without
this marker is hidden because its extrema may include changing venue sets. Saved files are retained,
and other historical indicators remain available. Deploy frontend/backend together; new verified OI
history accumulates after restart.

## Aggregate CVD

Each trade contributes signed quote notional:

`signed_notional = price × BTC quantity × (buyer initiated ? +1 : -1)`

The calculation follows **Perp Imbalance Meter** on page 4 of
[`pecker_dashboard.pdf`](../backend/pecker_dashboard.pdf):

- Accumulate aggressive buy minus sell volume separately for perpetuals and spot.
- Calculate `raw = cumulativePerpDelta - cumulativeSpotDelta` at each candle.
- Find the minimum and maximum of observed raw imbalance values over the latest 1,440 candles,
  including the current candle.
- Calculate `score = 2 × (raw - minRaw) / (maxRaw - minRaw) - 1`, clamped to [-1, 1].

The PDF specifies 1,440 five-minute bars, equivalent to five days. This application uses the same
1,440-candle count on every selectable timeframe. Larger candles sum minute deltas first.
With continuous data the lookback spans one day at 1m, five days at 5m, fifteen days at 15m,
thirty days at 30m, and sixty days at 1h, subject to available retained history.
Only the min/max lookback rolls: cumulative CVD does not reset at a calendar boundary and is
not replaced with a rolling sum. There is no synthetic zero observation in the min/max range.
The arbitrary starting offset of cumulative CVD cancels from the normalization formula.

A flat range, including a single observed candle, produces score zero. Partial history is used
immediately without a warm-up label; candle slots with missing observations count toward the
1,440-candle limit but do not contribute extrema, and have no background. Live updates replace
absolute minute deltas to avoid double-counting.
Scores use only observations through the candle being colored; panning, zooming, and future
extremes do not rescale earlier scores. Chart retention and indicator backfill remain fourteen days.
Older candles use whatever preceding data is available within that retained history. At 1h,
fourteen days provides about 336 candles, so the indicator uses those without waiting for 1,440.

**Adaptations from the PDF:** its sources are Bybit perpetuals and Bitstamp spot, while this app
keeps its four-venue spot/perp aggregates in matching quote-notional units. The PDF does not specify
base versus quote volume units, a flat-range fallback, or background opacity. Here positive scores
use blood red (`#d02030`), negative scores use cyan (`#2596be`), and display opacity is
`0.5 × abs(score)^1.5` with zero transparent. The 50% maximum and nonlinear intensity curve
are visual approximations chosen to resemble the supplied reference screenshot, not formulas
specified by the PDF. Weak scores fade toward black; extreme scores remain subdued behind OI.
The full-height background blends the mapped colors between candle centers, preserving each
candle's exact color at its center. Sign changes pass through black at the interpolated zero;
there is no purple blend or EMA. The first and latest observations hold their colors to their
outer half-candle edges. Missing observations remain blank and are not blended across. This
visual interpolation does not change the CVD calculation or its normalization. The background
remains behind the thin white OI line, instead of the PDF's horizontal meter. These choices match
the described normalization technique, not the original feed values or exact appearance. A positive score means raw imbalance is above the midpoint of
its recent range; it does not necessarily mean raw imbalance itself is positive.

`trade_delta` is additive to live CVD messages and persisted minute rows. It records aligned
perp/spot quote deltas and whether observation began at the minute's start. Legacy rows without
these deltas remain unavailable for the new background; weekly cumulative totals are not guessed
into candle deltas. New observed history persists across weekly file partitions and restarts.
The first observed minute after startup or a gap remains partial. Legacy weekly CVD counters remain
on the wire for compatibility but are not used by the combined pane.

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

## Aggregate tape speed

The middle lower pane shows aggregate trades per displayed candle as a one-physical-pixel white
line. It sums observed spot and perpetual trade records from the configured Binance, Bybit, OKX,
and Hyperliquid feeds. This is a count, not volume or trades per second; a five-minute candle sums
its available one-minute counts. The in-progress candle grows as trades arrive, and repeated
absolute updates replace its count rather than adding it again. Zero is valid; missing counts
remain unavailable and break the line. Startup and feed gaps can produce partial counts.

Historical Binance counts come from the number-of-trades field in official minute klines;
other venues count validated, deduplicated archive trade records. Counts reflect each source's
reporting granularity, which may group executions, rather than a universal count of individual
matches. The existing archive validation and full eight-feed requirement apply to backfilled counts.
Legacy saved rows without counts are enriched without replacing live CVD. Version-1 trade caches
refresh automatically; OI, funding, and liquidation caches remain reusable.

## Retained liquidation data

Liquidation collection and historical fields remain available internally, but no longer have a
chart pane. Long and short quote-notional totals are retained separately.

Only USDT-margined BTC perpetual contracts are included; coin-margined/inverse contracts
(such as BTCUSD_PERP, BTCUSD, and BTC-USD-SWAP) are rejected by the symbol filters.
USD and USDT notionals are treated at parity. Larger timeframes sum longs and shorts separately.
Repeated live updates replace that minute's totals rather than adding them again. These are dollar
notionals, not counts of accounts or orders. Funding is displayed in the bottom pane.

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

## Aggregate deviation bands

The displayed gray center and deviation bands use candle-volume weighting, following the PDF's
HLC3 VWAP formula. For each candle on the selected chart timeframe:

`typical_price = (high + low + close) / 3`

`VWAP = sum(volume × typical_price) / sum(volume)`

`variance = sum(volume × (typical_price - VWAP)²) / sum(volume)`

The frontend computes the weighted population variance with Welford's online update. Outer bands
are VWAP ± 2.5σ; inner bands are halfway out, at ±1.25σ. The existing Binance candle-volume series
is quote notional (USD/USDT traded), and that same convention is preserved here and in the red/cyan
lines. This is volume weighting, but it is not a switch to base-BTC volume or to the PDF's Bitstamp
price feed. No OI values or server OI-weighted band moments enter the displayed VWAP calculation.

Band anchors scale with the selected chart timeframe:

| Chart timeframe | Band period / reset |
| --- | --- |
| 1m | Daily, 00:00 UTC |
| 5m | Weekly, Monday at the configured session open (default 13:30 UTC) |
| 15m / 30m | Monthly, first day at 00:00 UTC |
| 1h | Quarterly, Jan/Apr/Jul/Oct 1 at 00:00 UTC |
| 4h / 1d | Yearly, January 1 at 00:00 UTC |

All timeframes, including 5m, derive their bands from the displayed candles after aggregating
canonical minute OHLCV. The forming candle is included and recalculated against its saved prefix,
so live replacements never double-count volume. Zero-volume candles add no weight; invalid inputs
break the line. Corrections to older prices or volume rebuild all dependent bands. Legacy server
`bands` and `band_moment` observations remain readable but are never used as chart band values.
The configured weekly opening is passed from the profile to the frontend's 5m band calculator.

Derived bars carry an explicit `bandSessionStart` for band rendering. Monday boundaries therefore
do not break monthly/quarterly/yearly bands. Calendar boundaries remain stable when panning or
changing zoom. The colored CVD-anchored VWAPs use their own rolling flow rule, independent of these resets.

Only available retained observations are used; the app still retains fourteen days of history.
Monthly, quarterly and yearly bands can therefore represent a partial period, not full-period
statistics. `bandObservedFrom` and `bandPartial` identify truncated/gapped candle input. Bands
can be calculated as soon as price candles with traded volume are available; historical OI
snapshots and raw OI moments are no longer required. Changing the weighting does not extend the
fourteen-day price-history retention limit.

### Rolling Deviation Bands

Chart settings includes a separate **Rolling Deviation Bands** toggle. It uses the same HLC3,
quote-volume weighting and ±1.25σ / ±2.5σ bands over the latest **1,440 candles on the selected
timeframe**, including the forming candle. Each new candle replaces the oldest; calendar
boundaries do not reset it. Older volatility can leave the window, allowing the bands to contract.
Live replacements update the current candle without adding another observation.

Rolling bands are dashed gray; calendar bands remain solid gray. Either overlay or both can be
enabled. With both enabled, separate percentage guides use `A` for calendar-anchored bands and
`R` for rolling bands. Both share one macro set of red/cyan CVD-anchored VWAPs; the rolling
overlay additionally displays micro anchors and the price/flow entry setups described below.

The rolling legend shows the available candle count out of 1,440. Until that count is reached,
bands use the available history; a full count with incomplete candle inputs is marked `partial`.
The window counts available aggregated candles. With continuous data, 1,440 candles span five
days on 5m, fifteen days on 15m, and sixty days on 1h. The existing fourteen-day history retention
therefore cannot provide a fully warmed 15m or higher-timeframe window. Changing timeframe
recalculates the window from that timeframe's candles.

### CVD-anchored VWAP overlays

Rolling Deviation Bands has two independent scales of the same CVD anchor rule:

- **Micro:** a 144-candle extrema window, thin dashed red/cyan lines.
- **Macro:** a 1,440-candle extrema window, solid red/cyan lines.

Both use the selected timeframe's candles and 50% line opacity. On 5m the windows span twelve
hours and five days respectively with continuous data. "Fractal" here means the same rule at
two lookback scales, not confirmed price-pivot fractals or an estimate of a cycle's exact duration.
A micro restart does not reset the macro line, nor vice versa. They can coincide, particularly
while history is shorter than 144 candles. Available history is used during warmup at either
scale. Calendar bands alone retain the original macro anchor display without entry labels.

The red and cyan automatic anchored VWAP overlays use candle-volume weighting, with
`mid = (high + low) / 2`: red's source is `(high + mid) / 2 = (3 × high + low) / 4`, and cyan's
source is `(mid + low) / 2 = (high + 3 × low) / 4`. Thus red uses the upper half of each candle
and cyan its lower half; the close is not part of either source. "Mid" means candle HL2 here,
not the order book's bid/ask midpoint. These sources apply to both micro and macro scales,
including the legacy calendar overlay. Both initialize at
the first valid closed candle (an unmarked seed). The lines share the CVD/funding red-and-cyan
palette at 50% opacity, with solid-color markers and text for readability. Internal `teal`
field names remain for compatibility.

Restarts follow **new rolling extremes of cumulative perpetual CVD minus cumulative spot CVD**,
the same underlying difference that drives the CVD background. They do not depend on the color
opacity, price extremes, deviation-band touches, calendar resets, or a subsequent price rejection.

- **Red:** the difference strictly exceeds all previous available observations within the current
  scale's window (144 micro / 1,440 macro) and rises from the preceding candle.
- **Cyan:** the difference strictly falls below those previous observations and falls from the
  preceding candle. This measures relative flow, not an automatic buy/sell direction.
- The window includes the current candle, matching the background, so comparisons exclude the
  current observation and cover up to 143 / 1,439 preceding candles. Ties never trigger. An old extreme
  leaving the window cannot trigger on its own without an actual new move in the difference.
- Each side starts only at the first record in a run. Consecutive records or equal readings do not
  move the anchor. An observed decline rearms red; an observed rise rearms cyan. A subsequent
  strict rolling record can then start another segment. No arbitrary cooldown or price filter applies.
- Both the current and preceding flow observations must have complete coverage and finite deltas.
  Missing/incomplete flow cannot trigger or rearm. Recovery establishes a new observed baseline
  before decisions resume. The background's existing accumulation of available deltas is preserved;
  these checks do not reconstruct missing history. Price/volume must be valid to place an anchor.
- Short history is usable after two valid observations. Until all 1,440 candles are available,
  extremes refer to the available portion of the window, not a fully warmed-up window. On 5m this
  covers up to five days; on 15m up to fifteen days, exceeding the current fourteen-day retention.
  Earlier data or data corrections can therefore revise anchors.

The forming candle is evaluated on every received update. A hollow circle labelled
`CVD HIGH · LIVE` or `CVD LOW · LIVE` previews a fresh qualifying breakout at that candle's
high/low; it can move or disappear before close. Existing confirmed VWAPs remain intact while
this provisional anchor is shown. The preview series uses the existing dashed styling (a single
forming-candle anchor has only one point). When the next candle arrives, a qualifying preceding
candle is committed with a filled circle. No additional candle or reversal is required, and no
marker is backdated to an earlier price extreme. Completed segments are retained without a
connecting jump at restarts.

Detection exposes `confirmedIndex`, `triggerIndex`, `trigger` (`cvd-new-high`/`cvd-new-low`),
`triggerCvdScore`, `triggerCvdDifference`, and `previousCvdExtreme`, plus separate `livePreviews`.
Unchanged historical inputs produce prefix-causal confirmed decisions. The final display candle
is treated as forming until the next candle update, including after reconnecting.

These are flow-based anchor references, not validated entry signals. The screenshot/PDF does
not disclose the author's restart rule; this simpler CVD rule is an experimental interpretation.
The gray bands retain their HLC3 volume weighting and respective calendar or rolling periods.

### Experimental CVD + anchored VWAP entry setups

With Rolling Deviation Bands enabled, each scale evaluates a separate second stage after a
confirmed, non-seed CVD anchor. An anchor circle alone is not an entry marker. Setup triangles
are labelled `MICRO` or `MACRO` and `BUY SETUP` or `SELL SETUP`:

- **Buy:** after a cyan anchor, the perp-minus-spot CVD difference increases; price closes above
  its previous close and above both the prior candle's cyan VWAP and its updated value. Price
  must have crossed from a previous close at/below the prior VWAP, or touched that prior VWAP
  with the current low. This combines a reclaim or support retest with relative-flow recovery.
- **Sell:** after a red anchor, the difference decreases; price closes below its previous close
  and below both prior and updated red VWAP. The previous close must be at/above the prior VWAP,
  or the current high must touch it. This is the symmetric rejection/resistance retest.
- Both candles need complete finite flow and valid positive price/volume inputs. A setup cannot
  occur on the anchor candle itself, on an initial seed, or once that anchor is 144 / 1,440
  candles old. Each side allows one confirmed setup per anchor, independently at each scale.
- Forming-candle setups are hollow triangles labelled `LIVE`; they can disappear. A filled
  triangle means the rule held at the candle close, not that its trading outcome was successful.
  Confirmed events use only information available through that candle; data corrections or
  newly available earlier history can still revise reconstructed results.

These are explicit research rules, not backtested optimal entries, and they do not execute orders.
The CVD input is a **relative perp-minus-spot difference**, not proof that total buying/selling
pressure reversed. Micro and macro setups do not require agreement with each other. The general
use of VWAP as a support/resistance reference is described in
[TradingView's VWAP documentation](https://www.tradingview.com/support/solutions/43000502018-volume-weighted-average-price-vwap/);
that does not validate this app's specific entry rules or their profitability. Evaluate fees,
slippage, withdrawn live previews and out-of-sample outcomes before interpreting them as a strategy.

### Improving signal quality: research priorities

Live price/high/low changes necessarily allow provisional signals to change. This is the same
realtime-versus-historical distinction described in [TradingView's repainting documentation](https://www.tradingview.com/pine-script-docs/concepts/repainting/).
No intrabar hit rate can be reconstructed faithfully from final candle OHLC alone.

The following are hypotheses to evaluate, not additional filters silently enabled in the chart:

1. **Order-flow reversal after extension.** Compare the existing normalized perp-minus-spot regime
   with fresh, complete-coverage spot/perp signed-flow changes. Test whether failing aggression or
   divergence improves rejection quality; a positive normalized CVD level alone does not prove selling.
2. **Trend context.** Compare reversal setups in flat versus strongly sloping calendar VWAP regimes,
   using only prior observed values. Test a separate trend-following VWAP retest rule rather than
   assuming every outer-band touch should reverse. Report the rejected opportunities as well as wins.
3. **Participation and execution.** Evaluate complete-coverage BTC OI changes, tape activity, spread,
   and available depth as separate additions. OI is not directional by itself. Missing venues must
   remain missing, never interpreted as a sudden exit of positions.

Record the actual intrabar first-seen, withdrawn, and confirmed events with observation timestamps,
price, band/flow inputs and coverage before evaluating preview survival. Use longer synchronized
price/volume, spot/perp delta and verified OI history spanning several market regimes. The local
legacy minute archives do not establish the live preview's intrabar path or modern flow coverage.
Partial monthly/quarterly/yearly band history must be labelled and evaluated separately.

Compare this CVD-record anchor rule, the previous band-rejection rule, and each proposed addition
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

Startup automatically loads available history from the previous fourteen days without delaying live
collection. `data_management.enable_indicator_backfill` defaults to `true`, including when an old
configuration omits the setting. Set it to `false` to collect locally only.

| Indicator | Historical input |
| --- | --- |
| Price / candle-volume overlays | Binance closed perpetual candles |
| CVD background | Binance spot/perp candle taker-buy quote volume (`2 × buy − total`); individual Bybit, OKX, and Hyperliquid spot/perp trades |
| OI line | Binance five-minute OI and archived Bybit, OKX, Hyperliquid OI observations, normalized to BTC |
| Implied funding | Archived contemporaneous funding estimates weighted by available historical BTC OI; never substituted with settled funding payments |
| Deviation bands | Closing-minute venue prices and OI, using the same weekly moment formula as live collection |
| OI profile | Changes between consecutive valid closing-minute aggregate OI observations, placed at the contemporaneous OI-weighted price |
| Liquidations | Archived Binance, Bybit and OKX reported events, including long/short direction |

The remaining inputs come from [CryptoHFTData's public hourly archives](https://www.cryptohftdata.com/docs).
No API key or Python installation is required. Files publish approximately 15 minutes after an
hour closes, so a fresh installation can initially have a gap between archived and live data.
The worker retries missing and newly published hours every 15 minutes. It processes newer hours
first, progressively refreshes the chart, and limits requests to at most 50/minute. Downloading a
full two weeks involves thousands of requests and can take several hours depending on network
speed and archive availability.
Restarting reuses the summaries in `<data_dir>/indicator-backfill-v1`; raw archive trades are not
retained. Old cache hours expire as the fourteen-day window advances.

Validation checks instrument names, timestamp units and bounds, finite positive prices/sizes,
aggressor sides, duplicate/conflicting trade IDs, OKX contract units against its instrument
metadata, BTC price ranges against Binance candles, and Binance minute quote-volume consistency.
Earlier-hour trade replays are excluded. Out-of-order OI is not moved to arrival time or carried
indefinitely. Funding uses observation time (including the older OKX timestamp correction) and
only normalizes a non-Hyperliquid rate when adjacent observed settlement transitions establish its
period. Hyperliquid funding is hourly. Archive files and decoded row counts have size limits.
Downloads time out, honor rate-limit backoff, and retry without stopping live collection.
After eight consecutive failures from one archive feed, that feed pauses until the next
pass while other feeds continue. Missing liquidation archives therefore do not block
older tape-speed or CVD history. Local hours with CVD but no trade counts remain eligible
for backfill; a recorded count of zero is valid data.

Each metric is merged separately: recorded local CVD/OI/bands take precedence, and archive
derivatives never replace locally recorded minutes. Repeated imports replace their previous
contribution rather than adding it again. Historical band moments also seed live band calculations;
their separate checkpoint contribution prevents double-counting after a restart. Historical
profile bins are separate from live bins and are replaced on refresh.

These checks detect common corruption and coverage problems; they cannot prove an archive has
every trade. CVD requires all eight source files for a minute and uses the available week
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
Logs report unavailable/rejected files and pass progress. `/health/detailed` also reports archive-pass
status, cached file counts, failed requests, and live per-venue feed freshness. Prometheus exposes
`indicator_backfill_cached_files`, `indicator_backfill_cvd_minutes`, and
`indicator_backfill_failures_total`. The optional network integration check is:

```sh
cargo test -p backend live_archive_smoke -- --ignored --nocapture
```

The OI-weighting release starts a new aggregate history: `indicator_state.v4.json` and
`minute_metrics.v7.<session>.jsonl`. Older files remain on disk but are excluded because they
contain different weighting methods or venue sets. Aggregate CVD/band state starts fresh at this
upgrade; Binance price history remains available. Subsequent restarts restore the new state.
WebSocket schema 14 uses bits 0–3 for Binance, Bybit, OKX, and Hyperliquid. Rebuild/deploy backend
and frontend together, then reload existing browser tabs.

The earlier OI-calendar implementation added optional `band_moment` fields to schema 14 band updates and schema 7 saved
minute rows without invalidating old files. Updated backfill fills missing raw moments even in
legacy rows that already have weekly bands, while preserving observed live moments. Deploy/restart
the updated backend to publish those legacy diagnostic inputs. The current volume-weighted chart
bands do not depend on them and work with existing candle messages.

Long/short fields are additive to minute-history schema 7. Older total-only rows remain readable,
but their directional bars stay unavailable because their side cannot be reconstructed. New
observed minutes with no events have zero for both sides. Mixed old/new timeframe bars are partial.

The perpetual premium pane and its backend calculations have been removed, including rolling
spot VWAP aggregation, premium messages/metrics, and `spot_vwap_window_secs` configuration.
Remove that setting from custom configuration files. Older saved rows remain readable; their
premium fields are ignored. Funding still reads exchange-reported rates (including Binance's
`premiumIndex` endpoint); no local perpetual premium calculation is required.
