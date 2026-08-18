# Phase 5: execution and risk

## Purpose

This phase adds authenticated exchange interaction behind a deterministic order manager and an
independent, fail-closed risk engine. Correct state and bounded loss are more important than model
availability: a missing model means no new trade, while an unknown exchange position requires
immediate reconciliation.

## Component boundaries

Keep these responsibilities separate:

- **Forecast model:** expected return/distribution and confidence.
- **Strategy policy:** desired target position or proposed order intent.
- **Portfolio allocator:** translates opportunity into requested exposure.
- **Risk engine:** approves, reduces, or rejects exposure using hard rules.
- **Execution planner:** selects order type, price, quantity, and schedule.
- **Order manager:** owns the order state machine and idempotency.
- **Exchange adapter:** signs requests and maps exchange messages/errors.
- **Ledger/reconciler:** authoritative local view checked against exchange state.

The model cannot place orders directly or alter the risk engine's configuration.

## Order state machine

An order needs a stable client-generated identifier and explicit transitions such as:

```text
proposed -> risk_rejected
proposed -> approved -> submit_pending -> acknowledged -> partially_filled
                                             |                  |
                                             v                  v
                                      cancel_pending       filled
                                             |
                                             v
                                    cancelled / expired

submit_pending or cancel_pending -> unknown -> reconciliation_required
```

Network timeout does not mean rejection. The order manager must query by client order identifier or
reconcile through user/account events before retrying. A retry must not create a second economic
order.

## Pre-trade risk controls

At minimum, enforce:

- allowed venue, account, symbol, side, and order types;
- maximum order quantity and quote notional;
- maximum position, gross exposure, and leverage;
- maximum open orders and order/cancel rate;
- exchange price, quantity, tick, step, and minimum-notional filters;
- maximum spread, slippage estimate, and market impact;
- minimum forecast edge after costs and uncertainty buffer;
- fresh required market and account data;
- valid model, feature, strategy, and risk versions;
- adequate free collateral and liquidation-distance buffer;
- daily loss, drawdown, consecutive-loss, and concentration limits;
- cooldown around reconnect, depth resync, or repeated exchange errors.

Risk limits must be expressed in configuration with units, validation, safe defaults, and a version
recorded alongside each decision.

## In-trade and post-trade controls

- Reconcile fills, fees, funding, balance, margin, position, and open orders.
- Recompute exposure after every fill and material mark-price change.
- Use reduce-only semantics for emergency position reduction where supported.
- Prevent a protective exit from accidentally increasing or reversing exposure.
- Limit position age and strategy-specific inventory where applicable.
- Stop opening risk after a loss, drawdown, stale-data, health, or reconciliation breach.
- Record realized and unrealized P&L independently from model predictions.

## Kill switches

Provide independent manual and automatic controls:

1. disable new entries while allowing managed reductions;
2. cancel all open orders;
3. reduce or flatten positions according to a declared emergency policy;
4. disable authenticated trading until explicit operator reset.

Flattening during an outage can itself be dangerous. The policy must specify when to cancel, hold,
reduce, or flatten, and it must be tested with partial connectivity and partial fills.

## Credential and access safety

- Use dedicated API credentials for the bot.
- Do not grant withdrawal permission.
- Restrict permissions to required products and operations where supported.
- Apply exchange-supported IP restrictions where operationally appropriate.
- Load secrets from a secret manager or protected environment, never repository configuration.
- Redact headers, signatures, keys, balances, and sensitive account identifiers from logs.
- Rotate credentials and test revocation procedures.
- Keep live trading disabled when credentials or account eligibility are uncertain.

## Initial funded rollout

If all earlier gates pass, begin with an amount whose total loss is operationally acceptable, no or
minimal leverage, one symbol, one strategy, and one exchange adapter. Predeclare:

- maximum initial notional and position;
- maximum daily loss and total experiment loss;
- minimum number of live decisions and minimum elapsed time;
- comparison tolerances against shadow estimates;
- automatic stop conditions;
- criteria for increasing, retaining, reducing, or ending allocation.

Sizing may increase only through a reviewed configuration change. The model never scales itself
because recent P&L is favorable.

## Phase acceptance gate

Phase 5 is complete when the order manager and reconciler survive fault-injection tests, every hard
risk rule has unit/integration coverage, the kill switches have been rehearsed, credentials are
appropriately restricted, and a tiny-notional trial completes without unresolved discrepancies or
risk-limit violations.
