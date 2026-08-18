# Phase 6: production operations

## Purpose

A strategy that passed research and tiny-notional tests can still fail because data, software,
exchange behavior, or market structure changes. This phase defines the controls required to keep a
bounded automated system observable, recoverable, and subject to continuing revalidation.

Production does not mean permanently approved. It means the system operates within an explicitly
limited envelope and can automatically withdraw itself when assumptions stop holding.

## Service objectives

Define measurable objectives for:

- market and account stream connectivity;
- event receive delay and processing latency;
- decision and order-submit latency;
- depth sequence continuity and resync duration;
- order acknowledgement and reconciliation time;
- ledger consistency;
- model inference availability;
- data-root capacity and persistence health;
- alert delivery and operator acknowledgement.

Every objective needs a threshold, observation window, severity, and automated response. Alerts
without a documented operator action are incomplete.

## Monitoring surfaces

### Market data

- last event by venue, market, and stream;
- exchange-to-receive and receive-to-process latency;
- duplicates, reordering, dropped messages, and depth gaps;
- stale/unavailable metric rates and provenance changes;
- price/spread discrepancies across sources;
- backfill and canonicalization lag.

### Strategy and model

- decisions, eligible signals, trades, and rejection reasons;
- forecast and confidence distributions;
- feature missingness and drift;
- realized outcome by score bucket;
- turnover, holding time, and side/exposure bias;
- active artifact and configuration versions;
- divergence between live decisions and deterministic replay.

### Execution and risk

- order state counts and transition latency;
- partial fill, rejection, cancellation, and unknown-state rates;
- expected versus realized fees and slippage;
- exchange versus local orders, positions, balances, and margin;
- exposure, leverage, liquidation distance, P&L, and drawdown;
- risk-rule utilization, trips, cooldowns, and kill-switch state.

### System

- CPU, memory, disk, file descriptors, queues, and task health;
- persistence/checkpoint success and age;
- WebSocket and REST error/rate-limit responses;
- clock synchronization and certificate/credential expiry;
- process restarts, panic/error rates, and alert pipeline health.

## Audit log and ledger

Maintain immutable, correlated records for:

- source events and data watermarks;
- feature snapshots and forecasts;
- strategy intents and risk decisions;
- order requests, responses, user-stream updates, and reconciliations;
- fills, fees, funding, balances, positions, and P&L;
- configuration, model, schema, and code versions;
- operator actions and reason codes.

The exchange remains authoritative for actual orders, fills, and account state. The local ledger must
identify discrepancies, repair from exchange history, and retain the fact that repair occurred.

## Deployment and change management

- Build immutable artifacts with a code revision and dependency lock.
- Run schema compatibility, replay, backtest-regression, and risk tests before deployment.
- Deploy first to observe/shadow mode and compare with the currently approved artifact.
- Require reviewed promotion for paper and live modes.
- Change one important model, risk, or execution dimension at a time.
- Preserve the previous known artifact and a documented rollback procedure.
- Never roll back or rewrite the execution ledger.

## Strategy revalidation

On a fixed schedule and after material drift or drawdown:

1. freeze the newly accumulated interval;
2. run the approved deterministic replay;
3. compare forecast calibration, cost, fills, and P&L with expectations;
4. rerun walk-forward and stress reports without silently retuning thresholds;
5. decide to continue, reduce, pause, retrain, or retire;
6. record the decision and all research variants tried.

Retraining creates a new candidate model that must pass the same validation and promotion gates. It
does not replace the production model automatically.

## Incident response

Write runbooks for at least:

- stale or divergent market data;
- depth desynchronization;
- unknown order state;
- local/exchange position mismatch;
- repeated order rejection or rate limiting;
- drawdown or daily-loss breach;
- margin or liquidation-distance warning;
- model or feature drift;
- disk/persistence failure;
- compromised or accidentally exposed credential;
- exchange maintenance or product delisting;
- inability to cancel or reduce a position.

Each runbook states detection, automatic action, manual checks, recovery, reconciliation, escalation,
and post-incident evidence to preserve.

## Capacity and scaling

Increase capital only after observing live capacity and costs at the current level. Scaling review
must consider spread, depth, realized market impact, partial fills, liquidation buffer, concentration,
exchange/counterparty exposure, and degraded-operation loss. Historical percentage returns do not
imply that notional can scale linearly.

## Ongoing acceptance gate

Production authorization remains valid only while service objectives, data quality, reconciliation,
risk limits, live-versus-expected performance, and scheduled revalidation stay within their defined
bounds. A breach moves the system to the safest applicable state and requires explicit review before
new exposure resumes.
