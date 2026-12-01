# Trading research and shadow runtime

This is the BTC research foundation for deterministic replay, execution experiments, benchmark
comparison, and live shadow decisions. It has **no authenticated exchange adapter**. `live` is an
invalid configuration. Models cannot send orders or alter the frozen risk configuration. The existing
collector and frontend do not need to be restarted to use it.

Requires the same Node runtime as the feature publisher (Node 22.13+; replay pins the exact version).
The package has no additional npm dependencies. All commands below run from the repository root.

## Run the acceptance fixture

```bash
node --test packages/trading-lab/tests/*.test.js
node packages/trading-lab/cli.mjs demo --output artifacts/my-research-demo
node packages/trading-lab/cli.mjs verify --run artifacts/my-research-demo/base-trend
```

Output directories must be new. The demo is explicitly synthetic. Six benchmarks (flat, passive,
trend, mean reversion, fixed price-only, fixed equal-weight ensemble) run with identical inputs,
initial capital, policy size, and risk limits. A second scenario doubles fees, impact, and transport
latency and halves participation. `comparison.json` reports net/gross P&L, fees, funding, turnover,
drawdown, fill counts and eligible/blocked decisions. These values are not investment results.

The experiment registry records each attempted variant before execution, including failures.
Every completed trial is replayed and checked against its original decision and accounting log.
Price-only defaults to a fixed rule; fitted ridge models are produced by chronological evaluation.
The ensemble is a fixed benchmark, not a selected or trained ensemble.

## Replay recorded inputs

The offline exporter uses both journal writer locks and validates the existing checksum chains.
Use a restored or stopped data root. Do not stop a running acceptance soak to export it.

```bash
cargo run -p backend -- replay-bundle /path/to/restored-data BTCUSDT FROM_MS TO_MS /path/to/exports
node packages/trading-lab/cli.mjs compile --bundle /path/to/exports/CONTENT_HASH --output artifacts/my-tape
node packages/trading-lab/cli.mjs benchmarks --tape artifacts/my-tape --output artifacts/my-benchmarks
node packages/trading-lab/cli.mjs replay --tape artifacts/my-tape --model trend --output artifacts/my-replay
```

The content-addressed bundle contains a point-in-time seed and streaming raw/minute revision files.
Later corrections enter only at their validated durability boundary. An incomplete journal batch
cannot publish features. The compiler calls the existing shared `FeatureEngine`, using the same
versioned history window and closed-candle feature contract as the publisher.

The default offline schedule evaluates 5-minute features 121 seconds after the boundary and models
100 ms of feature computation. Both are explicit assumptions, not observed historical publication
timestamps. The library's `compileBundle` options also support a 15-minute schedule. Shadow replay
instead uses the actual received publication and local decision time.

The BTC compiler projects the observed Binance perpetual best bid, ask and displayed quantities
from verified order-book receipts. It replays the snapshot and update sequence and emits one
quote per durable batch. A sequence gap, stale book or reconnect withdraws the previous quote.
Where a book journal exists, trades cannot supply quotes during missing intervals. Older bundles
without a book stream use the explicitly marked trade proxy. Check the tape's `execution_model`
before comparing runs. Funding uses a fresh rate observed at configured 8-hour boundaries.
Realized settlement cash flows, queue position and depth beyond the top of book remain unmeasured.

## Chronological model evaluation

For the implemented BTC study, see the [BTC linear-leaf model guide](../../docs/automated-trading/linear-leaf-gbdt.md).

BTC study version 5 starts December 1, 2026 at 00:00 UTC. It uses 30 initial training days,
a 15-minute embargo and seven-day validation folds. The holdout starts January 27, 2027
at 00:00 UTC. Both boundaries moved forward two days before model comparison. The
original design is retained in `config/btc-study-v1.json`. Versions 2 through 4 retain their original feature profiles in the corresponding `config/btc-study-v*.json` files. Version 4 removed perpetual volume divided by opening OI. Version 5 adds the two decision-time book inputs. Use the corresponding pinned evaluator to reproduce an earlier run.
The November 29 BTC event and minute journals ended at 21:38:25 and 21:00:33 UTC,
respectively. The final book receipt was at 21:38:27 UTC. All three still ended there
at 02:55 UTC on November 30. Historical exchange downloads cannot recreate those local
observation times.

Install the offline trainer from the repository root using Python 3.10 or 3.11. Replay
and shadow inference run in Node using the serialized model.

```bash
uv venv --python python3.10 target/trading-lab-python
uv pip install --python target/trading-lab-python/bin/python -r packages/trading-lab/requirements.txt
node packages/trading-lab/cli.mjs evaluate --tape artifacts/my-tape \
  --design packages/trading-lab/config/btc-study.json --output artifacts/my-evaluation
```

For studies longer than 31 days, export consecutive intervals from the same restored journals.
Use the same millisecond for the end of one export and the start of the next. Supply the
content-addressed bundle directories in time order to either `compile` or `evaluate`.

```bash
node packages/trading-lab/cli.mjs evaluate --bundle /exports/FIRST --bundle /exports/SECOND \
  --design packages/trading-lab/config/btc-study.json --output artifacts/btc-consecutive
```

The compiler checks file hashes, journal cursors, book receipt identity and projection
version at each boundary. It advances one feature engine, decision clock and funding stream
across the joined input. Multi-bundle compilation requires cursor-bearing exports. A legacy
single tape can still be evaluated using conservative bounds from observed inputs.

Set `TRADING_LAB_PYTHON` to use an existing environment with the pinned dependencies.

The default `aggregate_relative_book` study profile requires complete multi-venue coverage. Its 13
inputs describe candle return and range, VWAP z-score and relative band width, OI z-score and
percentage change, cumulative flow imbalance, spot and perpetual signed-volume fractions,
the closing minute’s aggregate funding estimate on an eight-hour basis, Hurst, decision-time Binance perpetual spread in basis points, and 30-second depth-normalized OFI. See the
[feature definitions and units](../../docs/automated-trading/linear-leaf-gbdt.md#what-the-model-sees-and-predicts).
Previous `aggregate`, `aggregate_relative` and `aggregate_relative_v2` artifacts retain their original columns. Existing tapes can supply the new
profile wherever their point-in-time publications contain the required observed fields.
The `ohlc` profile uses return and range on
verified Binance perpetual candles with fresh Binance feed evidence. This profile supports
price-only research during cross-venue outages. While a market is selected or subscribed, the collector checks the five closed one-minute perpetual prices against Binance klines. It journals corrections when received and keeps independent trade-coverage gaps visible. Missing required features reject a decision.

For free historical BTC research, use `backfill` to export the 13-column dataset and `evaluate-archive` to train on it. [Commands, source coverage and clock assumptions](../../docs/automated-trading/linear-leaf-gbdt.md#training-from-historical-backfill)

Evaluation writes one row per pre-holdout publication to `decisions.jsonl`, including its
point-in-time journal identity, feature values, reasons for rejection, missing candle feed bits,
and matched entry/exit quote evidence when available. Rows are written as outcomes resolve.
The report pins the column order, dataset checksum, simulator configuration, source and code.
Labels and paper fills share arrival, acknowledgement, quote age and expiry timing. Labels measure
midpoint movement and separate bid/ask returns net of assumed fees and impact. Portfolio risk
limits, executable quantity and partial fills are evaluated by the simulator.

Each expanding fold requires 1,440 labeled training decisions on at least five UTC dates,
at least 64 training rows per fitted leaf and 80% labeled coverage in every full
24-hour segment anchored at validation start. The BTC schedule has 288 opportunities per
segment and therefore requires 231 distinct labeled slots in each of seven segments.
Scheduled opportunities include the end of the fold, where a label must mature before the
boundary. Each fold reports the scheduled and labeled counts per segment and the longest
run of missing slots, including gaps that cross segment boundaries. These are
research admission thresholds. The report lists daily scheduled, published and labeled
counts for compiled tapes, rejection reasons and undersized folds. The resolved design is
saved before fitting.

Fold admission also requires observed recording coverage from the study start through the test
end. Every five-minute bucket in that span must have evidence of collection, such as a book
observation or a durable minute revision. Repeated timestamps from stale inputs and generated
clock events cannot extend the recording. Eligibility and matched entry/exit counts are
reported separately for each UTC date and validation fold.

Ridge, ordinary LightGBM and LightGBM linear trees use the same feature columns, timestamps
and training-only standardization. Both boosters use up to 32 rounds and seven leaves per
tree. Each fold checks portable predictions against the reloaded native booster on every
validation vector. Each candidate then goes through base and pessimistic cost simulations
and deterministic audit replay. The fold directory contains `trained_ridge.json`,
`gbdt_constant.json` and `gbdt_linear.json`, each loadable with `--artifact`.
Insufficient history yields `insufficient_data`. All reports remain research-only.

New fitted models pin the entry policy in the artifact. For exposure increases the absolute
forecast must exceed the larger of the model threshold and
`log(ask / bid) + 2 × (taker_fee_bps + impact_bps) / 10000`. Each scenario supplies its
own costs and contemporaneous quote. Existing risk checks enforce quote freshness. Position
reductions use the existing exit rule. Loading a pre-policy fitted artifact in the current
engine pins the new rule and yields a new model ID. Historical runs replay with their bundled code.

The weekly comparison pairs forecasts by their decision timestamps in both scenarios.
It reports the linear model's net P&L, turnover and drawdown differences versus ridge
and constant-leaf boosting by week and across the study. P&L uses end-of-fold marked equity.
Turnover and P&L are summed across independently initialized weeks. Drawdown uses the
worst individual week. The frozen rule requires all planned folds, at least two complete
weeks and observed BBO data. In both scenarios total net P&L must be positive and higher
than both alternatives, with turnover and worst weekly drawdown no higher than either.
A qualifying result remains research-only.

## Live shadow observation and recovery

```bash
node packages/trading-lab/cli.mjs shadow --seconds 600 --output logs/my-shadow --control logs/my-shadow-control.json
node packages/trading-lab/cli.mjs verify --run logs/my-shadow
node packages/trading-lab/cli.mjs coverage --run logs/my-shadow
```

The coverage report reads the recorded shadow decisions and locally observed quotes. It counts
scheduled slots, publications, eligible decisions, entry matches and completed five-minute
labels by UTC date and hour. It includes the first matched pair of observed quotes. Use
`coverage --run DIR --from START_MS --to END_MS` for a half-open subwindow. It includes rejection reasons, missing trade feeds and the range of
rolling-indicator sample counts. A short observation can leave an outstanding label at its end.

The gated 24-hour check uses the local systemd user service `bitcoin-market-observatory`.
Enable it at boot with user lingering. Its `Restart=always` setting supervises the
collector independently of the terminal and chart. The live feature endpoint, new
journal sequences and a new book receipt establish recovery after a process restart.

```bash
mkdir -p logs/btc-collection
node --input-type=module -e 'import {model} from "./packages/trading-lab/models.js"; console.log(JSON.stringify(model("flat",{profile:"aggregate_relative_book"}).artifact))' > logs/btc-collection/flat.json
python3 scripts/gated_collection_check.py --output logs/btc-collection --artifact logs/btc-collection/flat.json
```

The monitor waits for an eligible publication, observes scheduled shadow decisions and
verifies the replay of a new five-minute label before starting the day. The day uses a
pinned collector PID and records through the final label horizon. The hourly breakdown
in `result.json` covers exactly the 24-hour health window. Each attempt gets a separate
directory. After an interruption, restarting the monitor collects new proof. A completed
result makes a subsequent invocation exit immediately.

BTC shadow requests the five-minute feature publication at 121 seconds after each UTC
five-minute boundary. The backend seals the snapshot when the next durable commit crosses
that cutoff. Corrections tied at the cutoff are included. Each slot has a bounded delivery
deadline. The audit records missed slots and the original timing of accepted publications.

Shadow polls the read-only Binance perpetual best bid and ask, records the receipt identity,
source and local observation times, and checks pretrade risk against quote age and the observed spread. Both sides and their
displayed sizes are preserved. A disconnect clears the quote. Repeated receipts retain their original age. An
approved shadow intent stays in the audit log. Replay reproduces decisions, forecasts and
risk verdicts using the recorded quote and decision clock.

A local control file is a one-way latch, for example:

```json
{"id":"operator-stop-001","action":"disable","reason":"operator stop"}
```

Supported controls: `halt_entries`, `cancel_all`, `flatten`, `disable`. A new unique ID identifies a
new command. There is no automatic reset. In the simulator, flattening cancels first, respects order
caps, submits only reduce-only quantities, and retries remaining inventory on later fresh markets.
Unknown orders must be reconciled first. Dust, absent liquidity, or unavailable data may prevent
flattening; reports retain the actual remaining position. `disable` blocks all subsequent orders.

The audit log is hash chained to its run metadata and fsynced before processing the next input.
Concurrent writers are refused. To resume a cleanly stopped shadow observation, use the same command
with `--resume`. After a process crash, first verify its durable prefix, then recover only a dead
writer's lock:

```bash
node packages/trading-lab/cli.mjs verify --run logs/my-shadow
node packages/trading-lab/cli.mjs recover-lock --run logs/my-shadow
node packages/trading-lab/cli.mjs shadow --seconds 600 --output logs/my-shadow --resume
```

A torn/corrupt tail is never silently discarded. Restore or inspect it before proceeding. Every run
bundles source files under `artifact/`; after a code change, replay with its pinned code and Node
version, for example `node logs/my-shadow/artifact/trading-lab/cli.mjs verify --run logs/my-shadow`.
This validates the historical run rather than silently substituting today's implementation.

## Accounting and execution boundaries

- Prices and quote money: integer USD millionths; quantity: integer BTC satoshis. Decimal strings
  cross I/O boundaries. Model features use floats, but accounting never does.
- Cost basis uses deterministic integer allocation; partial close, reversal, fees, funding and
  unrealized P&L reconcile separately. Fees round up; funding debits round up and credits down.
- Taker IOC only. No maker queue or optimistic touch fills. Fills require a later market observation,
  exchange time beyond submission/transport, acknowledgement, valid quantity/tick filters, bounded
  available depth, adverse-price protection and participation shared across orders.
- Client order and execution identities are idempotent; conflicting reuse fails. Unknown outcomes
  block new orders. Reconciliation must include account cash/position and all local order states,
  with a snapshot newer than the relevant local activity. Mismatches never overwrite the ledger.
- Risk checks instrument/account/type, quantity, notional, reserved open orders, position, collateral,
  order rate, spread/impact, market age, publication/coverage, cooldown, daily loss and drawdown.
  Stops latch and are independent of forecasts. Loss stops prevent additional risk; they do not
  guarantee a bounded loss while an existing position is exposed during an outage.
- This version caps leverage at 1x. It does not claim a venue liquidation/insurance model; insolvency
  invalidates the experiment. Exchange filters, fees and funding parameters are research assumptions
  that require verification/calibration before an execution adapter is written.
- Quote labeling streams the tape with only outstanding labels and accepted decision rows in memory.
  Replay keeps a bounded in-memory index for duplicate detection and spills exact identities to a
  temporary SQLite database for long runs. Audit replay streams records with a 64 MiB per-record bound.

The operational collector soak and research acceptance are separate. Passing synthetic/recovery
checks does not satisfy the 24-hour collection gate, establish alpha, or authorize autonomous orders.
