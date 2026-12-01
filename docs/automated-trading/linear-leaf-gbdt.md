# Training gradient boosted decision trees with linear leaves

The BTC study asks whether allowing the forecast to vary *within* a tree leaf improves five-minute BTCUSDT perpetual forecasts enough to cover trading costs. The evaluator fits ridge regression, ordinary boosted trees, and linear-leaf boosted trees using the same aggregate features and timestamps. The model produces a signed log-return forecast. The paper simulator decides whether that forecast justifies changing the position. [Study design](../../packages/trading-lab/config/btc-study.json) · [Paper configuration](../../packages/trading-lab/config/btc-paper.json)

## How a linear leaf contributes to a forecast

Each tree routes a feature vector through a series of threshold tests. An ordinary leaf contributes one fitted number. A linear leaf can contribute an intercept plus a fitted coefficient times each selected standardized feature. With squared-error regression, successive trees learn corrections to the forecast so far. The exported predictor sums one leaf contribution from each tree. LightGBM uses constant leaves for the first tree. [LightGBM 4.6 linear trees](https://lightgbm.readthedocs.io/en/v4.6.0/Parameters.html#linear_tree) · [Node predictor](../../packages/trading-lab/models.js)

For example, a tree might split on distance from VWAP and then on OI change. Within one resulting leaf, a larger OI change could produce a larger correction. A different leaf could learn a negative slope. These are hypothetical relationships. Hurst can help identify conditions under which a feature behaves differently. The sign of the **combined forecast** supplies direction.

## What the model sees and predicts

The BTC study uses the `aggregate_relative_book` profile. Eleven inputs describe the most recent closed five-minute candle. Two measure the Binance perpetual order book at the decision cutoff. The scheduled decision uses the journal state available 121 seconds after the boundary. Later corrections first enter a later decision. The rolling features use 1,440 five-minute bars (five days), including the candle being described. The table lists the 13 inputs in serialized order. [Feature vector](../../packages/trading-lab/models.js) · [Recording compiler](../../packages/trading-lab/tape.js)

| Indicator | Model input | Definition and interpretation |
| --- | --- | --- |
| Price movement | `close_open_log_return` | Log of Binance perpetual close divided by open. The sign gives the direction of this candle. |
| Price movement | `range_fraction` | (High − low) / close on the same candle. Measures its intrabar range. Both price-movement inputs are clipped to [−1, 1]. |
| Deviation bands | `close_vwap_zscore` | (Binance perpetual close − aggregate perpetual VWAP) / weighted price standard deviation. A value of +1 places the close one standard deviation above the center. |
| Deviation bands | `outer_band_width_fraction` | (Upper outer band − lower outer band) / VWAP. The outer bands sit at ±2.5 standard deviations, so this is five standard deviations divided by VWAP. A value of 0.05 means the full band spans 5% of VWAP. |
| Open interest | `oi_zscore` | (Aggregate closing OI − trailing mean closing OI) / trailing population standard deviation. Measures how unusual the outstanding position size is for this market’s recent history. |
| Open interest | `oi_change_pct` | 100 × (aggregate closing OI − opening OI) / opening OI, using the verified OI candle. A move from 80,000 to 80,400 BTC gives +0.5, meaning a 0.5% increase. |
| Cumulative flow | `perp_minus_spot_cvd_zscore` | Trailing population z-score of cumulative perpetual signed quote volume minus cumulative spot signed quote volume. A positive value places the cumulative difference above its recent mean. |
| Spot flow | `spot_signed_volume_fraction` | (Buyer-initiated − seller-initiated spot notional) / total spot notional for this candle. +0.4 corresponds to 70% buyer-initiated and 30% seller-initiated volume. |
| Perpetual flow | `perp_signed_volume_fraction` | Same calculation using perpetual trades and their own total. Comparing the two fractions shows which market has more one-sided aggression. |
| Funding | `funding_fraction_8h` | Each closed five-minute candle uses its final minute’s OI-weighted aggregate funding estimate. A value of +0.0001 means the estimate at that close was +1 basis point on an eight-hour basis. The next candle can have a different estimate as venue rates or OI weights change. Actual payments settle separately at each venue. |
| Persistence | `hurst_exponent` | Rolling detrended fluctuation estimate from five-minute log returns. It gives the model context about persistence. Direction comes from signed inputs and the fitted forecast. |
| Binance perpetual book | `binance_perp_spread_bps` | Best ask minus best bid, divided by their midpoint, times 10,000. A value of 1 means a one-basis-point spread. |
| Binance perpetual book | `binance_perp_normalized_ofi_30s` | Sum of signed best-quote order-flow changes over the preceding 30 seconds, divided by the time-weighted mean of bid and ask size at the best quotes. Positive values indicate bid-side pressure. Zero is a valid observation. |


Both band inputs use the same volume-weighted distribution of aggregate perpetual typical prices. They answer different questions. With VWAP at 100 and a close one standard deviation above it, a standard deviation of 1 gives a close of 101 and a width of 5%. A standard deviation of 2 gives a close of 102 and a width of 10%. The z-score is +1 in both cases. The inputs use the published statistics at the decision cutoff, independent of chart zoom and shading. [Band calculation](../../packages/market-features/rollingBands.js) · [Indicator definitions](../indicators.md)

The profile uses ratios, changes and rolling statistics so a different BTC price or a larger market can still produce comparable inputs. Raw OI, contract changes in BTC, and trade counts are available in source publications for inspection. The model receives the relative measures above. A missing observation or undefined ratio rejects the decision. For example, zero spot volume makes spot pressure undefined, while positive volume split evenly between buyers and sellers gives a valid zero. A flat band window has zero width and undefined price z-score. Fully observed flat OI and CVD windows use the indicators’ published convention of zero.

### Testing a hypothesis about traders’ incentives

For example, positive funding, growing OI and strong perpetual buying alongside balanced spot flow describe an expansion of open contracts while buyers cross the spread more heavily in perpetuals. Each new contract has both a long and a short. These observations leave the participants’ identities, motives and future response unknown. A testable question is whether the next five-minute return differs when spot buying also confirms the move, at comparable VWAP distance and band width. The tree can learn that interaction without a prescribed trade direction. Evidence of an edge comes from performance after costs on held-out weeks. To test the incremental value of width, compare the full profile with a version omitting width on the same eligible timestamps and reserve the final holdout for the frozen choice.

An eligible decision needs fresh feeds, complete required features, and valid rolling history. For example, 1,440 CVD samples can still include an uncertified bar and leave the window partial. A label also needs a fresh Binance perpetual best bid and ask at entry and exit. The matcher applies modeled latency and expiry, then starts the five-minute horizon from the matched entry. A disconnect or timeout can leave an otherwise eligible decision unlabeled. [Eligibility](../../packages/market-features/eligibility.js) · [Label matcher](../../packages/trading-lab/evaluate.js)

The target is `log(exit midpoint / entry midpoint)`, where midpoint is `(bid + ask) / 2`. A forecast of `0.001` means approximately 10 basis points of upward movement. Under the base assumptions, increasing exposure requires a forecast magnitude above 14 basis points in round-trip fees and impact **plus the observed log spread**, subject to the model’s five-basis-point floor and the simulator’s risk checks. That 10-basis-point forecast would produce no new exposure. [Entry policy](../../packages/trading-lab/engine.js)

## Training from historical backfill

Choose a half-open interval of completed UTC hours. The exporter fetches missing free source files, reuses verified hourly summaries, and persists its own research cache outside chart retention. A bounded BTC example can be run from the repository root.

```bash
cargo build --release -p backend --bin backend
node packages/trading-lab/cli.mjs backfill \
  --from 2026-11-24T12:00:00Z --to 2026-11-24T13:00:00Z \
  --cache trade_data/study-history/BTCUSDT --output logs/my-btc-archive
```

Add `--offline` to use the cache without downloading. Use a new output directory for each export. Each decision in `decisions.jsonl` contains its 13 ordered values or explicit missing entries, its source evidence and any matched entry and exit quotes. The manifest gives availability per column, daily counts, recording spans and reasons for rejected rows. `minute-sources.jsonl` identifies the venue, hour, provider and content hash behind the candle inputs.

The export starts candle reconstruction more than five days before the first decision. Historical training assumes that the archived version of a closed minute was available by the scheduled cutoff, 121 seconds after the five-minute boundary. Historical revisions and network delay can therefore make a retrospective result differ from a live recording. Funding uses the interval inferable when the rate was observed. Every required trade feed must have minute evidence or an exchange archive covering a quiet minute. A missing feed can affect the rolling imbalance or bands for the next 1,440 bars.

When the primary archive has a gap in Hyperliquid spot or perpetual trades, the exporter reads consecutive finalized HyperCore blocks from SQD’s public, keyless endpoint. It matches maker and taker fills by trade ID and counts each trade once, using the taker side for signed volume. It checks the count and base volume against Hyperliquid’s five-minute candle, or its hourly candle when the five-minute reference is unavailable. If a fill trades outside the published candle range, the exporter requires the same extreme in an independent capture of that minute or the exact execution from Hyperliquid’s account-fill API. A quiet minute can contribute zero only when the surrounding blocks and venue totals verify it. [SQD fills dataset](https://sqd.dev/learn/hyperliquid-perps-data/) · [Hyperliquid market data](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint)

For every recovered interval, `minute-sources.jsonl` records the market, finalized block range, stream checksum, venue candle and any additional price evidence. The research cache keeps this evidence for offline replay. Historical coverage depends on overlapping source retention. Hyperliquid publishes its most recent 5,000 candles at each interval, and SQD documents keyless access for bounded evaluations. If a source is unavailable or the evidence disagrees, the exporter records the gap and excludes decisions whose inputs depend on it. [Hyperliquid candle retention](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint#candle-snapshot) · [SQD public access](https://sqd.dev/learn/hyperliquid-perps-data/)

For the two book inputs, the exporter replays checksummed Binance BTCUSDT perpetual snapshots and sequenced updates in capture order. Each decision uses only updates available by its cutoff on the provider clock. An unsynchronized book, a quote older than two seconds, or a gap inside the OFI window leaves the affected input unavailable. The exporter also requests the preceding and following book hours to establish continuity and finish five-minute labels. A repeated snapshot preserves an open label when the previous book is fresh and synchronized and the native update ID and every bid and ask match. A stale or changed book or a provider clock regression breaks continuity. Receipts from the live collector use its own durable clock. [Historical book archive](../order-book.md#historical-qualification-and-imports)

For November 24, 2026, 12:00–13:00 UTC, the primary archive left 100 Hyperliquid perpetual minutes and seven spot minutes unverified during reconstruction. Each decision had 1,420 of the required 1,440 band and CVD samples, and the hour yielded zero training rows. Finalized fills recovered all 107 missing market-minutes. All 12 decisions then had all 13 inputs, including 1,440 samples for bands, CVD and closing OI. All 12 matched entry and exit quotes and qualified for training. The final label crossed 13:00 UTC. The two Binance files agreed on update ID 12223827441478 and on all 28,247 bid levels and 30,257 ask levels at that boundary.

For a historical training run, export the full research interval and predeclare its origin and holdout boundary. The following command uses the existing study settings with the historical dates supplied in those two environment variables.

```bash
node packages/trading-lab/cli.mjs evaluate-archive \
  --dataset logs/my-btc-archive --output logs/my-btc-archive-fit \
  --design packages/trading-lab/config/btc-study.json \
  --from "$STUDY_START_UTC" --to "$HOLDOUT_START_UTC"
```

The one-hour example measures coverage. An admitted fold requires 30 initial training days, the 15-minute embargo, a complete seven-day test span and at least 80% labeled decisions in each test day. The evaluator fits ridge, ordinary boosted trees and linear-leaf boosted trees on identical complete rows. It saves each model and its out-of-sample forecast errors under the historical availability assumptions. The separate recorded-tape evaluator runs the execution-cost and weekly P&L comparison. [Fold admission and fitting](../../packages/trading-lab/evaluate.js)

## When a training run is informative

1. **Verify the live data path.** Inspect the collection monitor’s first matched aggregate label and hourly counts from scheduled decisions through matched exits. One verified label demonstrates the path works. The distribution of labels across the recording determines which folds can be evaluated. [Collection check](../../scripts/gated_collection_check.py)
2. **Use the frozen calendar.** Version 5 retains the prospective calendar used by versions 2 through 4. It starts December 1, 2026 at 00:00 UTC, uses 30 initial training days, and leaves a 15-minute embargo before each validation week. Training expands each week. The first validation week ends January 7, 2027 at 00:15 UTC, the earliest a complete first-fold result is possible. Evaluation stops before the January 27 holdout. [Study settings](../../packages/trading-lab/config/btc-study.json)
3. **Check where the labels fall.** The recording must cover every five-minute bucket from study start through fold end. Training requires at least 1,440 labeled rows across five UTC dates. Validation requires seven UTC dates and at least 231 of 288 scheduled slots in **each** successive 24-hour segment. A label must mature before its fold boundary. Both accepted and rejected folds report the longest consecutive stretch of unlabeled slots. [Fold admission](../../packages/trading-lab/evaluate.js)

Each fold fits its scaler on the training rows alone. Both boosters use the same squared-error objective, up to 32 boosting rounds, up to seven leaves per tree, a learning rate of 0.05, at least 64 training rows per leaf, and seed 17. The linear fits use `linear_lambda=1.0`. The evaluator checks every exported model’s validation forecasts against the native booster for both tree variants. [Trainer](../../packages/trading-lab/train_boosters.py) · [Evaluator](../../packages/trading-lab/evaluate.js)

## Run and interpret the comparison

Run from the repository root. The synthetic boosting test exercises native training, portable inference and paper replay. The trading-lab README includes the pinned Python environment setup and export commands. [Setup and recording export](../../packages/trading-lab/README.md)

```bash
node --test packages/trading-lab/tests/boosting.test.js
```

For a recorded study, substitute the paths to consecutive content-addressed bundles exported from the same restored journals. Use a fresh output directory. The evaluator checks continuity before fitting.

```bash
node packages/trading-lab/cli.mjs evaluate \
  --bundle /exports/FIRST --bundle /exports/SECOND \
  --design packages/trading-lab/config/btc-study.json \
  --output artifacts/my-evaluation

jq '{status, rejected_folds, weekly_comparison}' artifacts/my-evaluation/evaluation.json
```

Read `rejected_folds` first. If the status is `insufficient_data`, inspect segment counts, rejection reasons and `decisions.jsonl` to locate the missing evidence. For an admitted fold, `fold-1/` contains `trained_ridge.json`, `gbdt_constant.json`, and `gbdt_linear.json`. Each fitted artifact records feature order, scaling and training provenance.

The selection rule requires paired timestamps, successful replays, observed book data, all planned folds and at least two complete weeks. In both the base and pessimistic scenarios, the linear model must earn positive total net P&L, exceed both alternatives’ net P&L, and keep turnover and worst weekly drawdown at or below each alternative’s. Drawdown is measured within independently initialized weeks. A passing comparison supports further shadow research. [Weekly comparison](../../packages/trading-lab/benchmarks.js)
