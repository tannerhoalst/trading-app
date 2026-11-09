# Automated trading implementation checklist

This is the ordered implementation backlog for the [automated trading system plan](README.md).
Complete tasks in phase order unless a task is explicitly research-only or safety infrastructure
that can be developed earlier. Checking a task means its code, tests, documentation, and acceptance
evidence are complete—not merely that an initial implementation exists.

The research/shadow increment is documented in [the trading laboratory](../../packages/trading-lab/README.md).
Checked items below refer to this single-instrument, taker-only research implementation. They do
not imply calibrated order-book execution, a production exchange adapter, validated alpha, or
completion of any phase's promotion gate.

## Current foundation

- [x] Collect Binance BTCUSDT spot and perpetual live market data.
- [x] Build one-minute perpetual candle state.
- [x] Calculate aggregate spot/perpetual CVD, open interest, VWAP bands, and
  open-interest profile.
- [x] Attach field-level provenance and stale/unavailable behavior to historical/live metrics.
- [x] Persist raw spot and futures trades and completed live minutes.
- [x] Keep the current application read-only with no authenticated trading endpoints.

## Phase 0: decisions and safety boundaries

- [ ] Confirm the exchange, account, products, API automation, and intended deployment location are
  permitted for the operator and jurisdiction.
- [ ] Define the initial traded instrument, spot/perpetual account arrangement, and maximum capital
  that may eventually be placed at risk.
- [ ] Define the first research horizons: 5 and 15 minutes by default.
- [ ] Define initial hard risk limits and emergency behavior before writing an execution adapter.
- [ ] Define the minimum historical coverage and market regimes required for model evaluation.
- [x] Adopt an experiment-naming and versioning convention.
- [x] Record the rule that models cannot change hard risk limits or directly call exchange APIs.

## Phase 1: canonical data foundation

See [Phase 1](01-data-foundation.md). The implemented market-data subset and acceptance evidence
are documented in [the research data contract](../research-data-contract.md). Broader items below
include future order-book, account, and execution work and remain separate gates.

### Storage and schemas

- [ ] Select and document one canonical runtime data root.
- [ ] Audit `trade_data/` and `backend/trade_data/`; determine provenance and safely consolidate or
  archive the unintended root without losing unique records.
- [ ] Define versioned canonical schemas for trades, klines, OI, premium,
  funding, liquidations, minute metrics, and account events.
- [ ] Standardize exchange, receive, decision, and candle timestamp units.
- [ ] Define stable deduplication keys and ordering rules per event type.
- [ ] Define decimal precision and units for price, quantity, quote notional, rates, and P&L.
- [ ] Add explicit quality flags for stale, missing, duplicate, reordered, reconstructed, and
  sequence-gap state.
- [ ] Add a Parquet dependency and implement atomic partition writers.
- [ ] Implement deterministic JSONL/raw-to-canonical conversion.
- [ ] Write partition manifests with schemas, time bounds, counts, gaps, checksums, and code/config
  versions.
- [ ] Add schema migration and backward-compatibility tests for existing persisted minute rows.

### Additional collection

- [ ] Persist local receive time beside exchange event time for all live feeds.
- [ ] Persist Binance perpetual depth snapshots and sequenced deltas.
- [ ] Persist mark price, index price, current funding, and historical funding observations.
- [ ] Persist exchange symbol status, tick/step/minimum-notional filters, and relevant changes.
- [ ] Support a configured actual maker/taker commission schedule.
- [ ] Persist server-time/clock-offset observations.
- [ ] Reconcile raw trades with exchange one-minute candle volume and trade counts.
- [ ] Retain raw decision inputs long enough to reproduce every evaluated/live decision.

### Quality and recovery

- [ ] Implement daily and arbitrary-range data-quality reports.
- [ ] Detect and report missing minutes, depth gaps, duplicates, reordering, and clock anomalies.
- [ ] Report per-field availability, staleness, and provenance coverage.
- [ ] Add disk-usage projections, retention configuration, and capacity alerts.
- [ ] Define raw, canonical, feature, experiment, ledger, and backup retention policies.
- [ ] Back up schemas, manifests, experiments, and ledgers without secrets.
- [ ] Test restoration into an isolated temporary data root.
- [ ] Demonstrate deterministic canonicalization and ordered replay for a fixed fixture.

### Phase 1 gate

- [ ] Produce and review the Phase 1 acceptance report: deterministic manifests, documented units,
  explained gaps, successful replay, and one active data root.

## Phase 2: causal features and models

See [Phase 2](02-features-and-models.md).

### Feature engine

- [ ] Define a versioned point-in-time feature-row schema.
- [ ] Use receive/availability time to prevent late-event lookahead.
- [ ] Calculate multi-window returns, realized volatility, ranges, and session state.
- [ ] Calculate causal VWAP/band, POC, value-area, and session-boundary distances.
- [ ] Calculate changes and acceleration in spot/perpetual CVD.
- [ ] Calculate OI changes, comparable-quote spot/perp basis, mark/index basis, and funding state.
- [ ] Calculate liquidation impulses and causal decay features.
- [ ] Calculate spread, microprice, depth, and imbalance at 5/10/25/50 basis-point bands.
- [ ] Add missingness, stale-feed, resync, and receive-latency features/eligibility flags.
- [ ] Prohibit frontend viewport normalizations from entering model features.
- [ ] Add feature unit tests with hand-calculated fixtures.
- [ ] Add a causality test that appending future events cannot change an earlier feature row.
- [ ] Persist versioned feature tables and input manifests.

### Labels and experiment registry

- [ ] Define 5- and 15-minute forward-return labels from the first legal execution time.
- [ ] Add conservative net-return labels with fees, spread, slippage, and funding.
- [ ] Add maximum favorable/adverse excursion and volatility labels.
- [ ] Define an event-based exhaustion/continuation sample without future-conditioned selection.
- [ ] Implement an experiment registry that records every tried variant and failure.
- [ ] Store hypothesis, datasets, folds, parameters, seeds, code revision, artifacts, and reports.
- [x] Create always-flat, passive-exposure, price-only, trend, and mean-reversion benchmarks.

### Model ladder

- [ ] Run descriptive event studies without optimizing thresholds on the evaluation period.
- [ ] Train and calibrate regularized linear/logistic baselines.
- [ ] Train a gradient-boosted tree baseline using the identical folds and features.
- [ ] Compare all models with price-only and simple-rule benchmarks.
- [ ] Inspect feature stability, signs, missingness dependence, and regime behavior.
- [ ] Implement deterministic artifact serialization and feature-schema compatibility checks.
- [ ] Define fail-closed behavior for missing, stale, or incompatible model inputs.
- [ ] Evaluate an OU model only on tested stationary residuals such as comparable-quote basis.
- [ ] Evaluate a causal filtered regime/state-space model if simple baselines justify it.
- [ ] Defer sequence neural networks until sufficient data and baseline evidence exist.
- [x] Defer reinforcement learning until the simulator has demonstrated realistic behavior.

### Strategy candidates

- [ ] Evaluate regime-conditioned exhaustion versus continuation at 5/15-minute horizons.
- [ ] Add funding, fees, capital usage, and legging risk to a delta-neutral basis study.
- [ ] Define forecast-to-target-position rules without using evaluation results to tune them.
- [ ] Define the expected-edge threshold as full cost plus uncertainty buffer.

### Phase 2 gate

- [ ] Produce and review the Phase 2 report showing a preregistered simple model improves on unseen
  chronological benchmarks before costs, or record that no usable signal was found.

## Phase 3: event-driven backtesting and validation

See [Phase 3](03-backtesting-and-validation.md).

### Simulator

- [ ] Define shared interfaces for event source, feature engine, model, policy, risk, execution, and
  ledger.
- [x] Implement a deterministic availability-time replay clock.
- [x] Implement a portfolio and cash/position/P&L ledger.
- [ ] Implement an order lifecycle with acknowledgement, partial fill, cancel, expire, reject, and
  unknown states.
- [x] Prevent fills at prices or events used to make the same decision.
- [ ] Model configured decision, transport, exchange, and cancellation latency.
- [ ] Model maker/taker fees, spread crossing, depth-based slippage, and partial fills.
- [ ] Model symbol filters, order rejection, rate limits, and unavailable/stale data.
- [ ] Model funding, margin, leverage, liquidation, and capital usage where applicable.
- [ ] Implement conservative maker queue/fill assumptions or restrict early tests to taker fills.
- [ ] Emit immutable decision, risk, order, fill, ledger, and performance logs.
- [x] Add deterministic replay and accounting-invariant tests.

### Validation

- [x] Implement rolling or expanding chronological walk-forward folds.
- [x] Purge and embargo overlapping label intervals at fold boundaries.
- [ ] Reserve a final untouched holdout before model/strategy selection.
- [ ] Fit transformations only on each fold's training interval.
- [ ] Report gross/net results by fold, regime, side, session, and order type.
- [ ] Report drawdown, expected shortfall, turnover, costs, exposure, trade count, and capacity.
- [ ] Add block-bootstrap or dependence-aware confidence intervals.
- [ ] Track and report the total number of experiments and model variants.
- [ ] Calculate multiple-testing-aware statistics for the strategy catalog.
- [ ] Run pessimistic fee, slippage, latency, missing-data, and fill scenarios.
- [ ] Run small parameter, start-time, and position-size perturbations.
- [ ] Perform an independent point-in-time leakage and fill-realism audit.

### Phase 3 gate

- [ ] Freeze the chosen strategy, costs, parameters, and thresholds before opening the holdout.
- [ ] Produce and review the Phase 3 report showing robust after-cost performance across regimes,
  or retain the system as research-only if it fails.

## Phase 4: shadow and paper trading

See [Phase 4](04-shadow-and-paper-trading.md).

### Runtime modes and records

- [ ] Add fail-closed `observe`, `shadow`, `paper`, and `live` runtime modes.
- [x] Keep `live` disabled by default and impossible to enable from model output/frontend input.
- [ ] Run shared feature/model/strategy code in replay, shadow, paper, and eventual live modes.
- [ ] Log live input watermarks, features, forecasts, proposed orders, risk decisions, and costs.
- [x] Implement a deterministic local paper exchange adapter.
- [ ] Add a supported exchange test/demo adapter for API plumbing where available and eligible.
- [ ] Add live-versus-replay feature and decision parity reports.
- [ ] Add feature, score, calibration, cost, and outcome drift monitoring.

### Failure drills

- [ ] Test market/account disconnect, reconnect, and depth resynchronization.
- [ ] Test stale auxiliary feeds and unavailable model artifacts.
- [ ] Test timeout/unknown-order reconciliation and duplicate user events.
- [ ] Test partial fill plus cancel/replace, rejection, and rate limiting.
- [ ] Test clock skew, process crash/restart, full disk, and corrupted checkpoints.
- [ ] Test manual and automatic kill switches in paper mode.

### Phase 4 gate

- [ ] Predeclare the shadow/paper trial duration, minimum decisions, and promotion thresholds.
- [ ] Produce and review the Phase 4 promotion report with no unresolved reconciliation, parity, or
  risk-bypass failures.

## Phase 5: authenticated execution and risk

See [Phase 5](05-execution-and-risk.md).

### Risk engine

- [x] Implement a separate, deterministic, fail-closed risk engine.
- [ ] Validate allowed venue/account/symbol/side/order-type configuration.
- [ ] Enforce maximum order, position, gross exposure, leverage, and open-order limits.
- [ ] Enforce daily loss, total drawdown, consecutive-loss, and concentration limits.
- [ ] Enforce spread, slippage, impact, forecast-edge, data-health, and model-version rules.
- [ ] Enforce collateral and liquidation-distance buffers.
- [ ] Add entry cooldowns after reconnects, resyncs, reconciliation failures, and repeated errors.
- [ ] Version and log the full risk configuration with every decision.
- [ ] Add unit tests for every risk rule and integration tests for interacting limits.

### Exchange and order management

- [ ] Implement a production exchange adapter only for an eligible configured venue/account.
- [ ] Implement signed requests, server-time offset, filters, rate limits, and backoff.
- [ ] Use stable idempotent client order identifiers.
- [ ] Implement the persisted order state machine and unknown-state recovery.
- [ ] Subscribe to and persist account, order, fill, balance, margin, and position events.
- [ ] Reconcile local state against exchange REST/user-stream state at startup and continuously.
- [ ] Prevent duplicate economic orders after retry/restart.
- [ ] Use and verify reduce-only emergency orders where supported.
- [ ] Prevent exits from accidentally increasing or reversing exposure.
- [ ] Add cancel-new-entries, cancel-all, reduce/flatten, and trading-disable kill switches.

### Credential safety

- [ ] Create dedicated credentials without withdrawal permission.
- [ ] Restrict API permissions/products and IP addresses where supported and appropriate.
- [ ] Load credentials outside repository files and redact secrets/sensitive account data from logs.
- [ ] Test credential rotation and immediate revocation.

### Tiny-notional trial and Phase 5 gate

- [ ] Predeclare maximum notional, leverage, daily loss, total loss, duration, and stop conditions.
- [ ] Run one strategy on one symbol with no/minimal leverage at operationally disposable notional.
- [ ] Compare actual fees, funding, fills, slippage, latency, and P&L with shadow expectations.
- [ ] Rehearse all kill switches and restart/reconciliation procedures with real exchange state.
- [ ] Produce and review the Phase 5 report with no unresolved discrepancy or risk-limit violation.

## Phase 6: production operations

See [Phase 6](06-production-operations.md).

### Observability and audit

- [ ] Define service objectives and automated responses for feeds, decisions, orders, ledger, disk,
  clock, and alerts.
- [ ] Add market-data latency/gap/staleness dashboards.
- [ ] Add strategy forecast, eligibility, drift, and calibration dashboards.
- [ ] Add order-state, fill, slippage, fee, funding, position, margin, and P&L dashboards.
- [ ] Add risk utilization, rejection, drawdown, and kill-switch dashboards.
- [ ] Correlate source event, feature, forecast, intent, risk decision, order, fill, and ledger IDs.
- [ ] Reconcile exchange/local positions, orders, balances, fees, and funding continuously.
- [ ] Alert on discrepancies and preserve reconciliation repairs in the audit log.

### Deployment and runbooks

- [ ] Build immutable versioned artifacts and configuration bundles without secrets.
- [ ] Add schema, replay, backtest-regression, risk, and failure tests to deployment gates.
- [ ] Implement observe/shadow canary comparison before live artifact promotion.
- [ ] Require explicit reviewed promotion and retain a tested rollback artifact.
- [ ] Write and rehearse every incident runbook listed in Phase 6.
- [ ] Back up and restore ledgers, manifests, configurations, and model metadata.

### Revalidation and scaling

- [ ] Define scheduled and incident-triggered strategy revalidation.
- [ ] Treat every retrained model as a new candidate that must pass all promotion gates.
- [ ] Define pause, reduce, retire, and re-enable criteria.
- [ ] Review realized capacity, impact, partial fills, and exchange exposure before each size increase.
- [ ] Require reviewed configuration changes for allocation increases; prohibit self-scaling.
- [ ] Record periodic continue/reduce/pause/retire decisions and supporting evidence.

### Ongoing Phase 6 gate

- [ ] Keep production authorization conditional on healthy data, reconciliation, risk, operations,
  live performance bounds, and scheduled revalidation.

## Deferred work

- [ ] Full-depth queue-aware market-making research after sufficient futures L2 and fill data exist.
- [ ] Hawkes/event-intensity execution models after event-history quality and coverage are adequate.
- [ ] Sequence neural networks after simpler models show stable incremental signal.
- [ ] Reinforcement-learning execution only after the simulator passes realism and exploitation tests.
- [ ] Additional venues/symbols only after the single-symbol ledger and risk system are proven.
