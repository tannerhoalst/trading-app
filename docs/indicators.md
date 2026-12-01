# Active indicators

The Open Interest, Tape Speed, and Funding Rate panes appear below price, in that order. Funding and trade-based indicators cover Binance, Bybit, OKX,
Hyperliquid, Coinbase, and Kraken when fresh data is available. Price-chart overlays remain available.

| Exchange | Spot | Perpetual / OI / funding |
| --- | --- | --- |
| Binance | BTCUSDT | BTCUSDT |
| Bybit | BTCUSDT | BTCUSDT linear |
| OKX | BTC-USDT | BTC-USDT-SWAP |
| Hyperliquid | UBTC/USDC, discovered from spot metadata | BTC |
| Coinbase | BTC-USD | Spot only |
| Kraken | BTC/USD | PF_XBTUSD |

Premium Index and liquidation collection have been removed, including their dedicated live feeds,
calculations, archive processing, and WebSocket fields. Old saved rows remain readable; obsolete
fields are ignored. Retired archive source IDs remain reserved so existing trade/OI/funding caches
keep their identities. Existing unused cache files are not eagerly deleted.
The original four venues use the archive provider's `mark_price` files because these contain funding estimates;
mark/index pairs are no longer processed.

Spot and perpetual quote notionals treat USD, USDC, and USDT at parity.

Open Interest shows green or red change candles. Tape Speed uses an orange one-physical-pixel
trace over CVD imbalance shading. Funding Rate uses a green or red one-physical-pixel trace on black.
Both shaded panes use blood red above z=+1, cyan below z=-1 and a black neutral region.
Their current-value boxes match the chart blue.

The fixed monochrome candle style uses filled white `#FFFFFF` bodies for closes above the open,
filled gray `#808080` bodies for closes below the open, and matching one-physical-pixel wicks.
Equal open/close candles have a thin white horizontal body. Candle colors are not configurable.
The compact header shows the BTC logo and a full 24-hour session bar that scales to the available width.
The off-session segment is transparent; its white baseline, boundary markers, and current-time marker remain visible.

## Aggregate open interest

Open interest is normalized to the selected base asset (BTC or ENA). OI observations are accepted only when Binance, Bybit, OKX,
Hyperliquid and Kraken all have fresh, valid OI. The same five venues supply historical and live candles.
Verified minutes carry venue mask 47. Earlier aggregate OI is rebuilt from exchange observations.

In **Chart settings → Open Interest**, choose **Line + candle changes** (default) or **Line only**. Both views show the white closing-OI line and its background shading.

Each displayed candle starts at zero and extends to verified closing OI
minus opening OI in units of the selected base asset. Increases are green, decreases are red,
and flat candles appear as a neutral mark at zero. Missing or unverified OHLC leaves a gap.
The axis is symmetric around zero and fits the largest visible absolute change. Each timeframe
uses its own aggregated open and close.

A one-physical-pixel white line plots verified aggregate closing OI above the z-score shading
and behind the candle bodies. Its range fits the visible OI closes independently of the change
axis. If an earlier minute in a five-minute candle is missing but the final minute has verified
five-venue OI, the white line and background use that close. The change body requires verified OI in every minute.
A missing close leaves a gap. While the rightmost visible candle has no verified close, the axis retains the last verified value. Historical candle extrema span the observed aggregate samples.

The background measures the **level** of closing OI. The server publishes `openInterestZScore`
using the population mean and standard deviation of verified closes in the trailing 1,440 chart
candles, including the current candle. Available observations contribute during warmup.
A flat window scores zero and a missing close has a null score. The color mapping, opacity and
interpolation match the Tape Speed CVD background described below.

Live `oi.ohlc` and persisted `open_interest_ohlc` carry `coverage_complete: true` to identify this
sampling rule (it does not imply uninterrupted coverage throughout the minute). Legacy OI without
this marker is hidden because its extrema may include changing venue sets. Saved files are retained,
and other historical indicators remain available. Deploy frontend/backend together; new verified OI
history accumulates after restart.

## Aggregate CVD

Each trade contributes signed quote notional:

`signed_notional = price × base quantity × (buyer initiated ? +1 : -1)`

The Tape Speed background uses cumulative perpetual CVD minus cumulative spot CVD.
The aggregate uses six spot and five perpetual feeds; quote currencies are treated at parity.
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

The implementation lives in [`rollingCvd.js`](../packages/market-features/rollingCvd.js);
[`ScoreBackground.js`](../frontend/src/lib/chart/renderers/ScoreBackground.js) handles drawing.
Calculation, missing-data, correction, opacity, and gradient-threshold checks are in
[`rollingCvd.test.js`](../frontend/tests/rollingCvd.test.js),
[`marketDataStore.test.js`](../frontend/tests/marketDataStore.test.js), and
[`cvdBackground.test.js`](../frontend/tests/cvdBackground.test.js).

`trade_delta` carries aligned perp/spot quote deltas in live messages and persisted minute rows.
Legacy rows without these deltas remain unavailable; weekly cumulative totals are not guessed
into candle deltas. The first observed minute after startup or a gap remains partial. Legacy
weekly CVD counters remain in storage/checkpoints for compatibility and are not transmitted.

## Aggregate Funding, OI weighted

This is the current estimated funding rate, not the last settled payment or the perpetual premium.
Each exchange supplies its current rate using its own funding calculation. Rates are polled every
60 seconds (10 seconds for the shared Kraken OI, mark, and funding ticker) and normalized to an eight-hour equivalent. Each publisher tick combines those rates
with the latest fresh base-asset open interest from the same venue:

`rate_8h = exchange_rate × 8 / exchange_funding_interval_hours`

`aggregate_rate_8h(t) = sum(rate_8h_i(t) × OI_i(t)) / sum(OI_i(t))`

Weights use base-asset open interest, not 24-hour trading volume. A venue contributes only when both its
rate and OI are available: rates expire after three minutes, and OI uses the configured freshness
limit (120 seconds by default). Missing, stale, nonpositive, or future OI is excluded. Zero and
negative funding rates are valid. If no venue qualifies, the rate is unavailable.

Binance, Bybit, and OKX intervals come from funding metadata; Hyperliquid rates are hourly.
Kraken's currently applicable relative hourly funding rate is multiplied by eight.
Binance's default is eight hours when its successful funding-info response contains no adjustment.

Each minute retains its last observed OI-weighted estimate. The five-minute chart and model use
the estimate from the candle’s closing minute. Successive candles can show different values
as venue rates or OI weights change, even between settlements. The eight-hour unit applies to
every observation. Other multi-minute chart candles also use their closing minute’s estimate.
Historical estimates use archived funding rates and contemporaneous OI when available.

The bottom pane shows Funding Rate as a one-physical-pixel line: positive values are green
(`#00cc00`), negative values red (`#ff3333`), and flat zero segments white (`#ffffff`).
Segments crossing zero change color at the interpolated crossing. There is no area shading.
Missing observations break the trace. The axis shows percent per eight hours and keeps zero
visible. Rates can move between settlements; an implied estimate is not a promised settlement
rate. Coverage remains in the data payload without a caption.

Sources: [Binance market data](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data),
[Bybit tickers](https://bybit-exchange.github.io/docs/v5/market/tickers),
[OKX funding](https://app.okx.com/docs-v5/en/#public-data-rest-api-get-funding-rate),
and [Hyperliquid funding](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/funding).

## Aggregate tape speed

The middle lower pane shows aggregate trades per displayed candle as a one-physical-pixel orange (`#ff9900`)
line. It sums observed spot and perpetual trade records from the configured Binance, Bybit, OKX,
Hyperliquid, Coinbase, and Kraken feeds. This is a count, not volume or trades per second; a five-minute candle sums
its available one-minute counts. The in-progress count appears as a separate orange mark and grows as trades arrive. Completed candles connect only across consecutive intervals, and repeated
absolute updates replace its count rather than adding it again. Zero is valid; missing counts
remain unavailable and break the line. Startup and feed gaps can produce partial counts.

Historical Binance counts come from the number-of-trades field in official minute klines;
other venues count validated, deduplicated archive trade records. Counts reflect each source's
reporting granularity, which may group executions, rather than a universal count of individual
matches. The existing archive validation and full eleven-feed requirement apply to backfilled counts.
Legacy saved rows without counts are enriched without replacing live CVD. Version-1 trade caches
refresh automatically; OI and funding caches remain reusable.

## Rolling Deviation Bands

Chart settings offers **Rolling Deviation Bands**, calculated by the server feature engine over the latest
**1,440 candles on the selected timeframe**, including the forming candle.

The server builds a perpetual high, low, close and quote-volume total for each venue on the
selected timeframe. Binance, Bybit, OKX, Hyperliquid and Kraken supply the perpetual inputs.
The main candlesticks show Binance prices.

For each candle, combine the venue highs, lows and closes separately using each venue's share
of total traded quote volume (USD, USDT and USDC at face value). Let `P = (weighted_high + weighted_low +
weighted_close) / 3` and let `V` be the total perpetual quote volume. Over the trailing window:

- The center is `M = sum(V × P) / sum(V)`.
- The population deviation is `sqrt(sum(V × (P − M)²) / sum(V))`.
- The gray inner and outer bands are at ±1.25 and ±2.5 deviations from the center.

Live replacements revise the forming candle. A venue with verified zero trades contributes
zero weight. Closed candles require certified perpetual coverage across all component minutes. Missing coverage produces a gap at that candle. A provisional candle
with trades observed at every venue can display while coverage is being finalized. Subsequent
bands use the valid observations in the window and carry partial status until coverage is complete.

Older minute records may contain only the Binance candle and aggregate trade totals. The archive
worker can restore band inputs from per-venue trade summaries with recorded ranges, closes and
volume, or from the Binance perpetual kline. Aggregate totals alone cannot recover historical
venue highs or lows. For historical recovery, the backend checks Kraken BTC trade files against Kraken's minute
trade counts and fetches missing executions. For Hyperliquid it also checks the next hourly file
for late fills and validates counts against exchange candles. Unresolved differences leave the
affected five-minute candles unavailable. See the [repair command](../backend/README.md#indicator-backfill)
to retry the retained window and include locally recorded executions.

The retained 5m history includes five days of warmup before the fourteen
displayed days. Larger timeframes can have shorter effective warmup.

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

Compare the rolling-band baseline and each proposed addition
one at a time on chronological held-out periods. Measure signal frequency, withdrawals, time to
confirmation, favorable/adverse excursion and net expectancy after realistic fees/slippage;
define entries/exits and act only after an observation was available.
CVD and total open interest remain sums, not weighted averages.

## Aggregate open-interest profile

The profile bins changes in aggregate BTC open interest at the contemporaneous OI-weighted
perpetual price. Contributor-set changes rebase the profile so venue freshness changes cannot create
false open-interest activity. The point of control and value area use absolute OI activity.

## Historical availability

Opening a chart enables collection and historical downloads for that selected market only.
About nineteen days of price candles are restored without delaying live collection. Five days plus one 5m alignment bucket are hidden warmup context for the displayed
fourteen-day chart. The server feature publisher retain that whole
range. Spot/perpetual trade-flow backfill uses the same nineteen-day-plus-five-minute range,
rounded outward to whole archive hours, so hidden CVD context is restored as well. Other
indicator archives (OI, funding) remain limited to fourteen days. `data_management.enable_indicator_backfill` defaults to `true`, including when an old
configuration omits the setting. Set it to `false` to collect locally only.

| Indicator | Historical input |
| --- | --- |
| Price / candle-volume overlays | Binance closed perpetual candles |
| Rolling deviation bands | Per-venue perpetual highs, lows, closes and quote volumes from all five perpetual venues |
| CVD background | Binance spot/perp candle taker-buy quote volume (`2 × buy − total`); Bybit, OKX, Hyperliquid and Kraken spot/perp trades, plus Coinbase spot trades |
| OI change candles and OI background | Fresh base-asset levels from the five perpetual venues, live or reconstructed from exchange archives. |
| Funding Rate | Archived funding estimates normalized to eight hours and weighted by historical base OI |
| OI profile | Changes between consecutive valid closing-minute aggregate OI observations, placed at the contemporaneous OI-weighted price |

Validated cached hours are reused first. For missing or revalidation-due trade-flow hours, Binance uses its official
minute-klines API, and Bybit/OKX prefer their exchange-owned daily trade archives:

- [Bybit perpetual archives](https://public.bybit.com/trading/) and
  [spot archives](https://public.bybit.com/spot/) use UTC calendar days. Perpetual timestamps
  are decimal seconds; spot timestamps are milliseconds. Both are normalized to event-time minutes.
- [OKX historical market data](https://www.okx.com/docs-v5/en/#public-data-rest-api-get-historical-market-data)
  supplies daily trade ZIP URLs. Its trade-file calendar is UTC+8, including discovery parameters;
  output minutes remain UTC. Perpetual quantities use the verified OKX contract multiplier.
- [CryptoHFTData's public hourly archives](https://www.cryptohftdata.com/docs) fill trade hours
  when an official day is unpublished, missing, rejected, or fails to download. Hyperliquid trades,
  Bybit, OKX, and Hyperliquid OI and funding estimates continue to use these archives. Settled funding
  rates and coarser OI are not substituted for the existing observations.

No API key or Python installation is required. Official files cover completed days and may publish
later; the hourly fallback usually publishes approximately 15 minutes after an hour closes.
Decoded official days, including misses, have a one-hour memory TTL and a 128-day-entry cap.
This avoids downloading a daily file separately for every hour while bounding memory and refresh age.
Missing hours in an otherwise valid daily file use the fallback. The queue reevaluates the clock
at every request boundary: the latest two eligible hours take priority, followed by missing older
inputs and overdue cache checks. When no recent job is pending, every fifth dispatch prioritizes
overdue cache validation so missing older files cannot starve corrections. Eligibility advances as new hours become available. Missing or
failed jobs defer for at least 15 minutes; idle workers wake every 30 seconds. Work runs in batches
of at most 128 jobs before refreshing metadata and health. CryptoHFTData and Binance have separate 50 requests/minute budgets; Bybit and OKX each
have a separate conservative 2 requests/second budget, shared across symbols. Official discovery,
file downloads, and retries each wait for chart selection. Chart refreshes are batched at completed-hour
boundaries after at least 30 seconds, plus a final flush. Only changed minutes are transmitted.
Reconstruction uses eleven minutes of preceding/following carry context; funding-interval changes
trigger a full rebuild. Initial cache scans also use full reconstruction. Downloading a
fourteen displayed days plus the hidden trade-flow warmup involves thousands of requests and can take several hours depending on network
speed and archive availability.
Restarting reuses the summaries in `<data_dir>/indicator-backfill-v1`; raw archive trades are not
retained. Old cache hours expire as the extended CVD retention window advances. Already cached trade-flow
hours are reused; older OI and funding files are not required for CVD reconstruction.
Cache schema 6 records `provider` (`binance_rest`, `bybit_archive`, `okx_archive`, or
`crypto_hft_data`), the venue/feed ID, event hour, units, observations, and normalized minute inputs.
Its validation metadata includes `checked_at_ms`, a SHA-256 content fingerprint, a monotonic
revision, and `reconciled` (validated exchange-owned input versus provisional fallback).
Fallback hours with an official provider become eligible for another check after one hour;
other fallback inputs after six hours; official inputs after 24 hours. These are eligibility
intervals, not delivery deadlines. Older compatible caches remain usable as `legacy` and enter
the refresh queue. A failed refresh retains the previous valid data, and official cached data
cannot downgrade to fallback. Identical content updates freshness without changing its revision;
changed content replaces the hour atomically and triggers dependent reconstruction. Unchanged
revalidation does not reconstruct history, append minute revisions, or publish chart updates.
Startup reconstructs the retained cache once. Newly discovered cache files, corrections, and
expired inputs invalidate their affected hours plus bounded carry-forward context. Advancing
eligibility alone reconstructs only the new hour and its context. Changes to inferred funding intervals
still require full reconstruction because they can affect earlier observations. Fingerprints
are checked again on cache reload. Reconciliation does not certify exchange completeness.

Validation checks instrument names, timestamp units and bounds, finite positive prices/sizes,
aggressor sides, duplicate/conflicting trade IDs, OKX contract units against its instrument
metadata, BTC price ranges against Binance candles, and Binance minute quote-volume consistency.
Earlier-hour trade replays are excluded. Out-of-order OI is not moved to arrival time or carried
indefinitely. Funding uses observation time (including the older OKX timestamp correction) and
only normalizes a non-Hyperliquid rate when adjacent observed settlement transitions establish its
period. Hyperliquid funding is hourly. Archive files and decoded row counts have size limits.
Downloads time out and retry without stopping live collection. CryptoHFTData 429/5xx responses
return immediately to the queue, releasing shared capacity. Provider-wide cooldowns honor
`Retry-After` (seconds or HTTP date), with a minimum 15-minute delay, across symbols and feeds.
Every actual request reacquires capacity and rechecks chart selection. Official HTTP retry waits
also release shared capacity before sleeping.
Daily CSVs stream through bounded decompression on the blocking pool, with cancellation on shutdown.
Limits are 128 MiB compressed, 1 GiB decoded, eight million rows/day, two million distinct IDs/hour,
and 4 KiB per record. Gzip/ZIP integrity, required headers, instrument/day bounds, aggressor side,
and duplicate consistency must pass before any hourly summary from a day is accepted. Files must
advance by event hour; numeric IDs must advance for new trades. Conflicting duplicates, hour
regressions, malformed records, and exceeded limits reject the day and use hourly fallback.
Identical duplicates within an hour are counted once. Empty days/hours do not certify zero activity.
After eight consecutive download or validation failures from one archive feed, that feed pauses
its fallback until the next pass while official Bybit/OKX days and other feeds continue. HTTP 404 means the provider has no file for that
hour; it leaves a gap, does not count toward this cutoff, and is checked again on a later pass.
This allows older archives to load even after consecutive missing hours. Local hours
with CVD but no trade counts remain eligible for backfill; a recorded count of zero is valid data.

Each metric is merged separately. Exchange candle corrections replace local closed candles;
a candle's validation time prevents an older cache entry from undoing a newer exchange response.
Archived trade flow replaces incomplete live values. Finalized live flow with all eleven feeds
observed and no known gaps remains authoritative; a finalized, verified live minute can supersede an archive estimate. Gaps revoke only the
affected trade feeds and live perpetual-band contributions. Live OI and funding observations retain their own provenance. A price-only bootstrap
does not alter indicator inputs. Repeated imports replace previous contributions rather than add. Rolling bands are recalculated from per-venue perpetual candles in the server feature worker;
legacy calendar-band moments are not active indicator inputs. Historical
profile bins are separate from live bins and are replaced on refresh.

Live trades retain exchange identities scoped by venue and market; Hyperliquid identities also
include event/block time. Feed coverage begins with the first valid identified trade or a confirmed Coinbase/Kraken trade subscription after
connection, and received heartbeats maintain it; a socket handshake alone is insufficient. Exact repeated deliveries count once. Conflicting duplicates, missing
IDs, malformed trades, Binance, Kraken, and Coinbase spot trade-ID gaps, disconnects, and rejected late events invalidate
coverage. OKX aggregated prints preserve their reported execution count. The identity cache is
bounded to 500,000 entries and approximately four minutes; exhaustion fails closed and marks a gap.
A bounded 120-second event-lateness allowance updates the correct minute, including event-time
open/close ordering. Finalization waits until minute end plus 120 seconds and runs even in quiet
markets. `coverage_mask` assigns two bits per venue (perpetual then spot), in Binance, Bybit, OKX,
Hyperliquid, Coinbase, Kraken order. `complete` requires all eleven feeds to cover the entire minute without a known
gap and `finalized=true`. Consecutive minute buckets alone never establish completeness. A later
gap discovery revokes published live completeness and permits historical repair. Feeds without
sequence guarantees still rely on observed socket continuity; this cannot prove every exchange
execution was delivered. Restarted feeds begin with no coverage claim; legacy flags lacking the
new evidence are downgraded when loaded.

Canonical storage carries independent candle/trade revisions. The backend allocates revisions only
when canonical values or authority change. Corrections behind the persistence cursor are saved again,
and a disk acknowledgement clears a dirty row only if its revision still matches. Writes batch
up to 256 rows per durable append. In on-demand mode, chart deselection drains pending updates after
collectors stop; service subscriptions continue independently. Schema 17 charts consume computed
publications with a separate publisher epoch and revision, including all dependent feature corrections.
Each new connection receives a full feature snapshot before accepting patches.

These checks detect common corruption and coverage problems; they cannot prove an archive has
every trade. CVD requires all eleven trade sources for a reconstructed minute and uses available paired history
immediately, with no warm-up label. Archive deltas retain `complete=false` because collector
continuity is unverified. OI is a closing-minute, as-of sample: Binance values can be up to five
minutes old, other venues up to two minutes old, and all five perpetual venues must qualify. Its historical OHLC is
based on observed levels at the minute boundaries. The sampled historical OI profile cannot
reproduce every change captured by the live feed; gaps rebase it instead of creating false activity.


See the provider's [known gaps and corrections](https://www.cryptohftdata.com/docs/data-gaps-and-corrections).
Logs warn on failed downloads or rejected data. `history.state` logs transitions between:

- `initial_backfill` covers missing older hourly summaries and cached Binance OI hours missing any of their twelve five-minute observations.
- `waiting_recent_archives`: older required summaries are present; only those recent hours have gaps.
- `reconciliation`: required summaries are present, with revalidation due or previous refreshes unresolved.
- `up_to_date`: required summaries are present and no reconciliation is currently due.

These are archive-cache states, not claims of complete exchange observations or bot readiness.
An hour becomes eligible fifteen minutes after it closes. Recent gaps that age beyond the two-hour
priority window are reported as older gaps. Qualifying complete local spot hours satisfy the same
requirements in both the scheduler and inventory. A retry cooldown never hides a gap.

`history.batch_completed` reports `outstanding_gaps`, `recent_gaps`, `older_gaps`, and
`revalidation_due` across the whole required window. Batch outcomes are separate:
`loaded_from_cache`, `new_archives`, `corrected_archives`, `unchanged_archives`, `missing_responses`,
`failed_requests`, `failed_cache_writes`, `reconstructed_rows`, and `published_rows`.
One archive means one source/hour summary. Zero missing responses in a batch does not mean zero
outstanding gaps. A failed cache write retains the previous inputs and leaves the hour unresolved.
Idle polls produce no repeated start/completion info messages; correction checks still continue.
Missing responses appear individually at debug level. `history.published` records the
changed-row count, reconstruction range, duration, and transmitted bytes; it does not certify
that every source was present. `/health/detailed` reports the same phase and batch counters under
`indicator_backfill.metrics`, plus `coverage` with per-source gaps, oldest missing hours, due
revalidations, and unresolved refreshes. Coverage is recomputed independently of the batch results.
The `incomplete_binance_oi_hours` counter tracks cached hours with missing Binance samples.
The collector retries these alongside missing archives. It requests Binance history first. If
the hourly fallback has gaps, it also checks the following receipt file for delayed observations
timestamped in the requested hour. Live per-venue feed freshness remains separately reported.
`history.official_day` logs accepted daily files; `history.official_missing` (debug) and
`history.official_rejected` (warning) explain fallback. `history_provider_hours_total{source,provider}`
counts successfully fetched hours, and `history_official_failures_total{source}` counts rejected
or failed official days. These request counters exclude cache hits and do not certify completeness.
The backfill status remains degraded while required archives are missing or refresh failures
remain unresolved. Routine due revalidation alone does not degrade health. Prometheus exposes
`history_outstanding_gaps{symbol,age="recent"|"older"}`, `history_revalidation_due`,
`history_unresolved_refreshes`, `history_reconstruction_skipped_total`,
`history_reconstruction_ms`, `history_reconstructed_rows_total`,
`history_published_rows_total`, `history_published_bytes_total`,
`indicator_backfill_missing_archives_total` (404 responses), and `indicator_backfill_failures_total`
(download/validation failures). The optional network integration check is:

```sh
cargo test -p backend live_archive_smoke -- --ignored --nocapture
```

Coinbase Exchange supplies USD spot trades only. Its trade-coverage bit is 9. Bit 8 is reserved. The complete trade mask is 3839.

The backfill worker pages Coinbase spot and both Kraken trade histories and fetches Kraken’s one-minute OI and relative funding history. A reconstructed CVD or tape minute requires trade data from all eleven feeds. Five-venue OI history uses fresh observations from each perpetual exchange. Gaps can persist for periods without recordings. Historical funding uses the venues with available rates and published OI, with the contributor set in `funding_venues`. A full 1,440-bar window on a five-minute chart spans five days.

This release writes `indicator_state.v6.json`, `minute_metrics.v8.<session>.jsonl`, and research journals under `research/six-venues/`. Earlier four-venue records stay on disk. Binance price history and existing per-source archive caches remain reusable. WebSocket schema 19 uses venue bits 0–5 in Binance, Bybit, OKX, Hyperliquid, Coinbase, Kraken order. Deploy the frontend and backend together and reload open browser tabs.

The current minute and checkpoint schemas omit retired band fields. The server feature worker computes bands from candle OHLCV. Remove `trading.deviation_band_multiplier` from custom configuration files;
all shipped configurations have been updated. Rolling bands retain their 2.5 multiplier.

Liquidation and premium fields in existing files remain readable but are ignored. Their collection,
calculations and chart payloads have been removed. Funding is stored under the legacy `derivatives`
key and normalized into computed bars in chart schema 19.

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
| Coinbase | BTC-USD (spot only) | ENA-USD (spot only) |
| Kraken | BTC/USD / PF_XBTUSD | ENA/USD / PF_ENAUSD |

The displayed ENA/USDT perpetual candles come from Binance. UENA is Hyperliquid's Unit Ethena
spot representation, used only for its spot-flow contribution; it is not the displayed perpetual.
Live spot identifiers are discovered by exact token name from Hyperliquid metadata, never by
substring (which could confuse UENA with HYENA). The archive uses `UENA_USDC` for that spot feed.
See [Hyperliquid's Ethereum deposit documentation](https://hyperliquid.gitbook.io/hyperliquid-docs/support/faq/deposit-or-transfer-issues-missing-lost/deposited-via-ethereum-network)
and [Unit's ENA integration announcements](https://t.me/s/hyperunit).

Open interest and trade quantities use the selected base asset, while CVD remains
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

The chart now consumes WebSocket schema 19 computed publications. See the
[server feature contract](research-data-contract.md#server-feature-publication); raw minute revisions
are reconciled on the backend, and the browser orders complete feature revisions rather than
independently merging or recalculating indicator inputs.

### Order-book imbalance and order-flow imbalance

Optional server-computed Binance BTC perpetual OBI and OFI panes are available in Chart settings → Order book / order flow. OBI offers best-quote and 1/5/10 bp bands; OFI offers raw BTC and depth-normalized values. Chart OBI is time-weighted, and chart OFI sums atomic message contributions within each candle. Missing coverage stays unavailable, and the forming candle is provisional. These use their own L2 recorder and live/replay feature engine, independent of the 1,440-candle indicators. See [the contract, historical import workflow, validation evidence and limitations](order-book.md).

## Hurst exponent

Use **Chart settings → Hurst Exponent (5m)** to show or hide this pane. Hiding it gives the space back to the price chart.

The five-minute pane shows the server's rolling DFA exponent. Each observation uses 1,440 consecutive closed five-minute candles (1,439 signed close-to-close log returns). Linear DFA measures RMS fluctuations in blocks of 8, 16, 32, 64, and 128 returns, averaging the squared detrending errors over all complete blocks at each scale with a stride of one return. The slope of log fluctuation against log block size is published at full precision as `features.hurstExponent` in the five-minute decision vector.

The copper trace shows the estimate directly. Overlapping blocks keep a one-bar update from repartitioning the entire window. The solid 0.500 line marks the uncorrelated-return reference. The axis badge shows the latest closed observation in view. Warmup, incomplete price coverage, a forming candle, or zero fluctuation at any scale yields `null`. A price gap requires a fresh five-day window. Historical corrections update affected estimates.
