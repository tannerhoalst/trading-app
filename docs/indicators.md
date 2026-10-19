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
extremes do not rescale earlier scores. The chart displays fourteen days, but the canonical store
retains nineteen days plus five minutes of price and trade-flow context. CVD scores are calculated
on the full timeframe-aggregated history **before** the hidden prefix is removed, and those
snapshots are passed through to the OI background renderer. With available trade-flow inputs,
every displayed 5m candle therefore has 1,440 observations, including the oldest displayed candle.
Live replacements, corrections to hidden or displayed deltas, and timeframe changes refresh these
snapshots. The renderer does not renormalize them against only displayed candles.

Each CVD snapshot includes `windowCount`, `sampleCount` (finite spot/perp pairs), and `partial`.
Missing pairs never count as warmup data; a partial candle makes its containing window partial.
Archive reconstruction retains its conservative partial-coverage flag even when all required
feeds are present. Partial scores remain usable while archives load, and missing observations
remain blank; downloading prices alone does not complete CVD warmup. At higher timeframes,
the same retained history may not supply a full 1,440-candle window for every displayed candle.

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

Only displayed observations are used for calendar bands; the chart displays fourteen days of history.
Monthly, quarterly and yearly bands can therefore represent a partial period, not full-period
statistics. `bandObservedFrom` and `bandPartial` identify truncated/gapped candle input. Bands
can be calculated as soon as price candles with traded volume are available; historical OI
snapshots and raw OI moments are no longer required. Changing the weighting does not extend the
fourteen-day chart display limit.

### Rolling Deviation Bands

Chart settings includes a separate **Rolling Deviation Bands** toggle. It uses the same HLC3,
quote-volume weighting and ±1.25σ / ±2.5σ bands over the latest **1,440 candles on the selected
timeframe**, including the forming candle. Each new candle replaces the oldest; calendar
boundaries do not reset it. Older volatility can leave the window, allowing the bands to contract.
Live replacements update the current candle without adding another observation.

Rolling bands are dashed gray; calendar bands remain solid gray. Either overlay or both can be
enabled. With both enabled, separate percentage guides use `A` for calendar-anchored bands and
`R` for rolling bands. Rolling mode owns the sequential colored VWAPs when both gray band versions are enabled;
the legacy calendar CVD anchors are suppressed in comparison mode.

The rolling legend shows the available candle count out of 1,440. Until that count is reached,
bands use the available history; a full count with incomplete candle inputs is marked `partial`.
The window counts available aggregated candles. With continuous data, 1,440 candles span five
days on 5m, fifteen days on 15m, and sixty days on 1h. The price download and minute buffers retain
**nineteen days plus five minutes**: fourteen displayed days, five days of hidden 5m warmup,
and a bucket of padding for minute/5m alignment. Rolling moments consume the hidden prefix
before any candle is supplied to the chart. Thus every displayed 5m candle has a full window
once the price download is complete and inputs are available. The hidden prefix never becomes
an anchor or extends the displayed chart; calendar bands and indicator display still use the
fourteen-day range. Price corrections in the hidden prefix rebuild the displayed rolling bands.
The same hidden prices also help other timeframes, but do not guarantee a fully warmed window
for every displayed 15m or higher-timeframe candle. Changing timeframe recalculates the window
from that timeframe's candles. Gray bands can display during warmup,
but colored anchor records require a full window of valid, positive-volume candles with no
partial inputs. The separate anchor legend displays the warmup count or incomplete-history state.

### Sequential anchored VWAPs

Rolling Deviation Bands calculates **one active red VWAP and one active cyan VWAP**, processing
all retained candles from oldest to newest on the selected timeframe. Anchor restarts use
**signed percentage-distance records alone**; neither a new price high/low nor a crossing of
the colored anchored VWAP is required. The gray bands retain their rolling 1,440-candle calculation.

For each candle, take the rolling center from its own fully warmed `rollingBands` snapshot,
the same volume-weighted HLC3 mean used to draw the gray bands:

- `openScore = 100 × (open - rolling VWAP) / rolling VWAP`
- `closeScore = 100 × (close - rolling VWAP) / rolling VWAP`
- The red score is the larger of these two; the cyan score is **closeScore only**.

Scores are expressed in percent: +3 means 3% above the rolling mean and −3 means 3% below it.
A 3% distance counts the same in quiet and volatile markets. The score does not divide by
standard deviation or measure distance from the colored anchored VWAPs. The gray bands still
use their existing standard-deviation widths. Distance from a mean is not a realized trading
return or a reversal forecast.

Both colors seed at the first valid positive-volume candle with a **fully warmed rolling window**
and a finite positive rolling mean. None of the startup candles can seed anchors or set global deviation records.
Thereafter, red restarts only when the open or close score is **positive and strictly greater**
than the retained red anchor's score. Cyan restarts only when the close score is **negative and strictly
less** than the retained cyan anchor's score. Each anchor's score uses the band snapshot at that
anchor candle, not today's bands. Equal scores retain the earlier anchor. Wicks do not directly
supply trigger scores, although high/low changes affect the HLC3 band calculation. A cyan anchor's
open never sets its record: a low open followed by a rebound cannot block a subsequent, more
extreme closing score. The forming candle's latest close is provisional until that candle closes.

The comparison is against the current anchor, not a separate rolling window of score records.
Records persist until superseded or a data gap reseeds the side. Scores require `windowCount`
and `sampleCount` of at least 1,440, plus `partial === false`. `sampleCount` counts only valid
positive-volume inputs, so zero-volume slots cannot fake a complete statistical window. Live
replacements replace that sample count rather than incrementing it. Readiness is evaluated
independently for every historical candle, never inferred from the latest candle's count.
Missing, partial, or insufficient windows and nonpositive or nonfinite rolling means cannot
seed or restart an anchor, or contribute to the global-score exception. Standard deviation
is not required for scoring; zero-width bands in a mature window do not block percentage
records. Existing lines still accumulate valid candle prices and volume while scores are unavailable.

For 5m, an additional five days of downloaded price history supplies warmup **before** the
fourteen-day displayed range. Anchors begin with the first displayed candle's mature band
snapshot; hidden prehistory cannot set anchor or global deviation records. When history is
still loading or unavailable, the chart honestly shows `Anchored VWAP · warming up N/1,440
candles` instead of using startup-sized variance. Longer timeframes may still need more
history; the extra five days specifically guarantees the displayed 1m/5m windows when complete.

Consecutive trigger candles of the same color form one group, retaining only the **most extreme
score** and its circle: highest open/close score for red, lowest close score for cyan.
A non-trigger candle or gap ends the group. If a new consecutive record
arrives, the group's earlier anchor is removed and the preceding segment extends to the candle
before its replacement. Initial seeds are not trigger groups. Completed segments never overlap
newer segments of the same color, and their volume is recalculated from retained anchors.

The colored lines remain volume-weighted prices: `mid = (high + low) / 2`, red uses
`(high + mid) / 2`, and cyan uses `(mid + low) / 2`, with the existing quote-volume convention.
The trigger candle belongs exclusively to the new segment. Both colors may restart on one candle,
at most once each. The deviation score selects the anchor; it does not change the VWAP's price source.

Lines and circles normally require **at least 72 candles**, counting the retained anchor and the
forming candle. A shorter active line is visible if its anchor is the most positive red score or
most negative cyan **close** score across all loaded usable history. This exception uses deviation,
not raw price. Zero is not an extreme. Completed segments still need 72 candles. Hidden segments
continue calculating and can restart; the renderer never connects lines across hidden segments.

Red circles sit above candle highs and cyan circles below lows, with their centers 7 CSS pixels
outside the wick. Filled circles identify closed anchor candles; hollow circles identify live
ones. Either an open- or close-based score can withdraw while the current rolling bands change.
A subsequent consecutive record can replace even a closed candle's anchor. Lines retain 50%
opacity; circles use solid colors. The legend reads **Anchored VWAP · percentage extremes**.

Unavailable/placeholder, invalid OHLC, or zero-volume candles end the current paths. The next
valid candle with a fully warmed, finite positive rolling mean seeds fresh anchors. `calculateSequentialVwaps`
exposes volume-weighted values, segments with `deviationScore` (percentage units), `candleCount`, `visible`, and
`visibilityReason`, and markers with the prior `anchorScore`, new `deviationScore`, triggering
body endpoint(s), previous anchor, visibility and live/confirmed status.

`barCount` supports historical prefix replay. A continuing trigger group can retrospectively
move its anchor and redraw the preceding segment, and the 72-candle visibility threshold can
later reveal a whole segment. Replay/backtests must evaluate each prefix rather than assuming
final plotted anchors were known at their historical timestamps. Corrections and newly loaded
earlier history can also change results. This drawing rule is not a validated trading strategy.

### Calendar-only legacy CVD anchors

With only calendar Deviation Bands enabled, the existing 1,440-candle CVD-record anchors remain.
Red restarts at the first strict perp-minus-spot CVD high in a run; cyan at the first strict low.
A pullback rearms that side. Ties and window expiry alone do not trigger. Complete flow is required
on consecutive observations. Both lines seed at the first valid closed candle without a marker.
They use the same high/mid and mid/low volume-weighted sources above, and retain completed
segments without connecting jumps. Live CVD-record previews remain hollow circles.
This legacy overlay is suppressed whenever Rolling Deviation Bands is enabled.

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

Startup automatically downloads about nineteen days of price candles without delaying live
collection. Five days plus one 5m alignment bucket are hidden warmup context for the displayed
fourteen-day chart. The backend snapshot and frontend canonical minute store retain that whole
range. Spot/perpetual trade-flow backfill uses the same nineteen-day-plus-five-minute range,
rounded outward to whole archive hours, so hidden CVD context is restored as well. Other
indicator archives (OI, funding, liquidations) remain limited to fourteen days. `data_management.enable_indicator_backfill` defaults to `true`, including when an old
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
