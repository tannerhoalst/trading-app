# Phase 4: shadow and paper trading

## Purpose

Offline simulations cannot fully reproduce live data delays, reconnects, exchange responses, and
operational mistakes. This phase runs the complete decision pipeline on live data without exposing
funded capital.

## Runtime modes

Use an explicit, fail-closed runtime mode:

| Mode | Market data | Orders |
| --- | --- | --- |
| `observe` | Live or replay | No strategy decisions required; current dashboard behavior |
| `shadow` | Live | Decisions and hypothetical orders are logged but never transmitted |
| `paper` | Live | Orders go to a local simulator or supported exchange test environment |
| `live` | Live | Authenticated production orders; compiled/configured off by default |

Changing to `live` must require an explicit startup configuration and valid risk configuration. It
must not be switchable by a model output or unauthenticated frontend request.

## Shadow trading

Shadow mode should produce exactly the records a live strategy would produce:

- input data watermark and health state;
- feature-set and model versions;
- forecast, uncertainty, and strategy rationale codes;
- proposed side, quantity, order type, price, and expiration;
- projected fees, slippage, funding, and risk usage;
- risk decision and every rejecting rule;
- hypothetical fills and marked P&L;
- comparison with the equivalent offline replay after data is finalized.

Use shadow mode to identify live/offline feature drift, unexpected decision timing, missing inputs,
clock problems, and backtest assumptions that do not hold in production.

## Paper trading

Two paper adapters are useful and serve different purposes:

1. **Local paper exchange:** deterministic fill rules, fault injection, and reproducible tests.
2. **Exchange test/demo environment:** authentication, signing, filters, rate limits, user streams,
   and order lifecycle integration.

Neither proves fill realism or profitability. Test environments can have different liquidity,
participants, matching behavior, and product availability from production.

## Drift and parity checks

Continuously compare:

- feature distributions with the training window;
- missing/stale rates and provenance mix;
- model score and confidence distributions;
- expected versus simulated spread, slippage, and holding time;
- shadow/paper decisions with deterministic replay decisions;
- predicted probabilities or returns with realized outcomes;
- current risk usage with backtested distributions.

All differences need tolerances and alerts. A parity failure should prevent promotion to funded
execution.

## Failure drills

Shadow and paper modes must exercise:

- market-data disconnect and reconnect;
- depth sequence gap and resnapshot;
- delayed/stale Bitstamp, OI, funding, or account data;
- exchange HTTP timeout with unknown order outcome;
- duplicate user-stream and fill events;
- partial fill followed by cancel/replace;
- rate limiting and temporary ban response;
- clock skew and timestamp rejection;
- process crash and restart with open orders/positions;
- full disk, corrupted checkpoint, and unavailable model artifact;
- manual and automatic kill switches.

## Promotion report

At the end of a predefined trial, generate an immutable report containing:

- start/end time, uptime, and number of eligible decisions;
- shadow/paper gross and net P&L;
- observed versus modeled costs and fill ratios;
- risk rejections and maximum risk utilization;
- parity, drift, stale-data, and reconnect incidents;
- unresolved order or position discrepancies;
- deviations from the offline acceptance thresholds;
- explicit approve/reject decision signed by the operator.

## Phase acceptance gate

The phase passes only after the chosen trial duration and minimum decision count are reached with no
unresolved reconciliation errors, no risk-limit bypass, acceptable live/replay parity, stable data
and model distributions, and acceptable net paper results under conservative fill assumptions.

Passing authorizes development and tiny-notional testing of funded execution. It does not authorize
normal position sizing.
