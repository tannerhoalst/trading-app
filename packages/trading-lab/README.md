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

**Current recorded execution inputs are trades, not order-book depth.** Compilation therefore
produces a labeled trade proxy: synthetic spread, half the print size on each quote side, capped
participation, configured impact and fees. Older/repeated Binance trade IDs do not manufacture new
liquidity. Funding uses a fresh last-observed rate at configured 8-hour boundaries; it is an estimate,
not an exchange settlement. Missing funding/mark evidence halts entries. These assumptions, along
with all source hashes, are written to the tape manifest. Such results are never promotion-eligible.

The execution engine also accepts explicit multi-level bid/ask snapshots and realized funding
settlements through its versioned event tape. Recording and validating those venue inputs is the
next execution-data prerequisite; the compiler does not invent historical depth.

## Chronological model evaluation

Provide a JSON design with integer millisecond fields:

```json
{
  "train_ms": 2592000000,
  "test_ms": 604800000,
  "embargo_ms": 900000,
  "horizon_ms": 300000,
  "holdout_start_ms": 1800000000000
}
```

These are illustrative durations and an illustrative boundary, not calibrated acceptance criteria.
Declare the real holdout and experiment design before inspecting results.

```bash
node packages/trading-lab/cli.mjs evaluate --tape artifacts/my-tape --design design.json --output artifacts/my-evaluation
```

Evaluation uses expanding chronological folds, purges overlapping labels, and applies the specified
embargo. Holdout observations are excluded before label construction. Entry labels start at the first
legal later execution observation. Signed gross returns and separate long/short cost estimates avoid
turning transaction costs into a spurious short forecast. Ridge fitting sees only each fold's training
rows. Artifacts retain training cutoff, training-data hash and design hash; the runtime rejects use
at or before the training cutoff. Each fold runs the trained model and all benchmarks through the
same simulator under both cost scenarios. Insufficient data produces `insufficient_data`, not a score.
Entry/exit quotes must be fresh and within the configured execution deadline; a delayed quote after
an outage cannot label an order that would already have expired. Invalid horizon/cost settings fail.

No reinforcement-learning training, learned ensemble selection, statistical significance claim,
or automated model promotion is enabled. Validate the simulator against observed depth/fills,
collect eligible histories across regimes, and preregister cost/robustness gates first. Future model
adapters must satisfy the same immutable `artifact` / `id` / `predict(publication)` interface; they
must pass these folds, execution scenarios, causal-input checks, and hard risk controls.

## Live shadow observation and recovery

```bash
node packages/trading-lab/cli.mjs shadow --seconds 600 --output logs/my-shadow --control logs/my-shadow-control.json
node packages/trading-lab/cli.mjs verify --run logs/my-shadow
```

Only the backend's read-only feature endpoint is called. The runtime saves the exact envelope,
input cutoff, durable boundary, publication timestamp, sequence/hash, feature/model/risk versions,
actual local decision time, model output, intent, risk result and estimated costs. A delayed callback
cannot backdate its decision. Ineligible publications are recorded as blocked observations.

Shadow never sends intents to an exchange or the paper simulator. It also does not synthesize a
fresh execution quote from a candle close. Without an independent fresh execution market, its
pretrade risk verdict rejects execution. This is intentional evidence of a missing prerequisite.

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
- Replay is streaming and has an explicit two-million-event identity limit. The label evaluator
  currently limits a partition to 200,000 events. Partition larger studies; do not remove limits to
  mask a memory problem. Audit replay streams records with a 64 MiB per-record bound.

The operational collector soak and research acceptance are separate. Passing synthetic/recovery
checks does not satisfy the 24-hour collection gate, establish alpha, or authorize autonomous orders.
