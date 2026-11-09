# Automated trading system plan

This section describes how to extend the Bitcoin Market Observatory from a read-only market-data
dashboard into a research platform and, only after explicit validation gates are passed, a guarded
automated trading system.

The first executable research/shadow increment is implemented in
[`packages/trading-lab`](../../packages/trading-lab/README.md): deterministic journal replay,
taker simulation, fixed-point accounting, benchmark comparisons, chronological ridge evaluation,
independent risk checks, reconciliation, kill controls, and durable shadow logs. Its documented
data/model limits and acceptance artifacts remain separate from the promotion gates below.

The objective is not to make the indicators issue unconditional buy and sell commands. The system
should estimate a conditional return distribution, compare the estimated opportunity with all
expected trading costs, and let an independent risk layer decide whether a position is permissible.
No model or backtest can guarantee profitability.

## Scope and non-goals

The plan covers:

- durable research-quality market data;
- causal feature generation and reproducible experiments;
- directional, basis, and market-microstructure strategy research;
- event-driven simulation and walk-forward validation;
- shadow, paper, and tightly limited live modes;
- exchange execution, reconciliation, risk controls, and operational monitoring.

The initial plan does not cover:

- managing money for other people;
- bypassing exchange, account, product, or geographic restrictions;
- high-frequency colocation or latency-sensitive market making;
- allowing a model to modify its own hard risk limits;
- treating paper or testnet results as evidence of live profitability.

Before connecting a funded account, the operator must confirm that the exchange, instruments, and
automation are permitted for the account and jurisdiction.

## Existing foundation

The current application already supplies much of the observation layer:

- one-minute perpetual OHLCV;
- aggregate spot and perpetual CVD;
- aggregate open interest;
- rolling VWAP and deviation bands;
- weekly open-interest-change-at-price profile;
- provenance and stale-data behavior for active indicators;
- persisted raw trades and completed live minute rows.

These measurements make the repository a strong starting point, but the application remains
read-only. Its display-oriented normalizations are not automatically valid model features, and
several event-only measurements have limited local history.

## Target architecture

```text
Exchange streams and REST history
              |
              v
     Validated raw event log --------> data-quality and gap reports
              |
              v
     Canonical research dataset
              |
              v
       Causal feature engine
              |
       +------+------------------+
       |                         |
       v                         v
Offline replay/backtester   Live decision snapshots
       |                         |
       v                         v
Model research ---------> Forecast / strategy policy
                                  |
                                  v
                         Independent risk engine
                                  |
                                  v
                       Execution and reconciliation
                                  |
                                  v
                         Ledger and monitoring
```

Backtest, shadow, paper, and live modes must share the same feature and strategy code. Only their
clock, market-data source, and execution adapter should differ.

## Implementation order and gates

| Phase | Purpose | Gate required to continue |
| --- | --- | --- |
| 1. Data foundation | Create one canonical, versioned, replayable dataset | Coverage, timestamp, gap, and schema audits pass |
| 2. Features and models | Test whether the available state has a causal predictive relationship | A simple baseline beats its benchmarks before costs on unseen data |
| 3. Backtesting and validation | Establish whether an apparent edge survives realistic costs and selection bias | Positive after-cost results across multiple walk-forward regimes |
| 4. Shadow and paper trading | Verify live decisions and operational behavior without funded risk | Stable decisions, reconciliation, and simulated P&L over a defined trial |
| 5. Execution and risk | Add authenticated orders behind hard limits and explicit enablement | Failure-injection and tiny-notional acceptance tests pass |
| 6. Production operations | Operate a bounded system with observability and incident procedures | Continuous monitoring and periodic strategy revalidation remain healthy |

A failed gate is a successful research result when it prevents an unproven strategy from reaching
capital. Phases may be developed in parallel where safe, but no later runtime mode may bypass its
preceding gate.

## Strategy families to investigate

The first research program should compare a small, preregistered set of hypotheses:

1. **Regime-conditioned directional trading:** estimate 5- to 15-minute returns from price
   location, spot/perpetual flow, tape activity, open-interest changes, premium, book state, and
   liquidation impulses.
2. **Event-based exhaustion versus continuation:** evaluate whether extreme price location and
   derivatives crowding lead to reversal or continuation after conditioning on confirming spot
   flow and changes in activity.
3. **Delta-neutral basis and funding:** compare spot/perpetual carry with fees, funding, capital,
   margin, and execution risk. Funding data is not yet collected and must be added first.
4. **Execution research:** optimize order type and placement after an economic signal exists.
   Market making is deferred until full-depth, queue, latency, and realistic fill data are present.

## Core decision rule

For horizon \(h\), a forecast should estimate the conditional log return and its uncertainty:

$$
\hat{\mu}_{t,h} =
E\!\left[\log(P_{t+h}/P_t)\mid\mathcal{F}_t\right].
$$

A directional trade is eligible only when the estimated opportunity exceeds the complete expected
cost and an uncertainty buffer:

$$
|\hat{\mu}_{t,h}| >
C_{\mathrm{fees}} + C_{\mathrm{spread}} + C_{\mathrm{slippage}}
+ C_{\mathrm{funding}} + C_{\mathrm{latency}} + B_{\mathrm{uncertainty}}.
$$

Eligibility is not authorization. Position, loss, drawdown, exposure, connectivity, and data-health
rules are evaluated separately by the risk engine.

## Documents in this section

- [Phase 1: data foundation](01-data-foundation.md)
- [Phase 2: features and model research](02-features-and-models.md)
- [Phase 3: backtesting and validation](03-backtesting-and-validation.md)
- [Phase 4: shadow and paper trading](04-shadow-and-paper-trading.md)
- [Phase 5: execution and risk](05-execution-and-risk.md)
- [Phase 6: production operations](06-production-operations.md)
- [Implementation checklist](todo.md)

The checklist is the execution backlog. These documents define why each item exists and what must
be true before it is considered complete.
