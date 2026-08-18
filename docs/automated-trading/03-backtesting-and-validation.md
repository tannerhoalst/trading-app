# Phase 3: backtesting and validation

## Purpose

This phase determines whether an apparent predictive relationship can become an executable,
after-cost strategy without lookahead, unrealistic fills, or selection bias. A backtest is a
falsification tool, not proof of future profitability.

## Shared event-driven simulator

The simulator should advance through canonical events in deterministic availability order. It must
call the same feature and strategy interfaces intended for shadow, paper, and live operation.

Required components are:

- replay clock and event source;
- point-in-time feature state;
- versioned forecast/strategy policy;
- portfolio and independent risk state;
- order-management state machine;
- exchange-specific fill and rejection model;
- cash, position, margin, funding, fee, and realized/unrealized P&L ledger;
- immutable event, decision, order, fill, and risk logs.

The strategy cannot fill at the candle close or book state used to create its signal. Its order
becomes eligible only after the configured decision and transport latency.

## Execution assumptions

Every report must identify and parameterize:

- maker/taker commission and fee tier;
- best bid/ask and spread at order eligibility time;
- market-order price impact based on available depth;
- limit-order queue/fill assumptions;
- decision, network, exchange, and cancellation latency;
- partial fills, rejections, expirations, and minimum-notional/tick/step filters;
- funding payments and their timestamps;
- borrow, interest, or capital costs where applicable;
- liquidation and margin rules for leveraged positions;
- downtime, stale data, depth resynchronization, and unknown order state.

Run sensitivity scenarios with worse costs and fills than the central estimate. A strategy that is
profitable only with optimistic maker fills is not ready for paper trading.

## Validation design

### Chronological walk-forward tests

Use expanding or rolling training windows followed by validation/test windows. Do not randomly
shuffle time-series rows. When labels overlap, purge observations whose information intervals cross
fold boundaries and apply an embargo appropriate to the maximum holding horizon.

Suggested structure:

```text
Fold 1: [train----------][validate][test]
Fold 2:      [train----------][validate][test]
Fold 3:           [train----------][validate][test]
Final:                              [untouched holdout]
```

The final holdout is inspected once after the strategy, parameters, costs, and acceptance criteria
are frozen.

### Regime coverage

Report results separately for:

- rising, falling, and range-bound price regimes;
- low, ordinary, and extreme realized volatility;
- positive and negative funding/basis regimes;
- high and low liquidity and tape activity;
- liquidation and exchange/feed stress intervals;
- UTC hour, weekday, and relevant market sessions.

A model may intentionally trade only certain regimes, but that eligibility rule must be causal and
defined before final evaluation.

## Benchmarks

At minimum, compare with:

- always flat;
- passive BTC exposure where economically relevant;
- simple time-series trend and mean-reversion baselines;
- the same entries with random direction or delayed signal;
- a model using only price/volatility features;
- the selected strategy before and after costs.

A sophisticated model should show incremental value beyond price-only information and not merely
profit from permanent long exposure.

## Required metrics

Do not select a strategy from win rate or annualized return alone. Record:

- gross and net P&L;
- return on allocated and peak capital;
- Sharpe and Sortino ratios with uncertainty estimates;
- maximum drawdown and time under water;
- expected shortfall and worst event/day/week;
- turnover, fees, funding, and modeled slippage;
- exposure, leverage, and inventory distributions;
- trade count, holding time, win/loss magnitude, and profit factor;
- calibration and error metrics for forecasts;
- performance by fold, regime, side, and order type;
- capacity as order size increases;
- sensitivity to delay, costs, missing data, and parameter changes.

Use block bootstrap or another dependence-aware method for uncertainty. Record the total number of
experiments and variants, and use multiple-testing-aware statistics such as the Deflated Sharpe
Ratio or Probability of Backtest Overfitting when comparing a strategy catalog.

## Leakage and realism audit

Before accepting a result, independently verify:

- all rolling features are causal and trained within their fold;
- no viewport-relative or final-dataset normalization entered the model;
- exchange history publication delay is represented;
- revised/reconstructed values were not available earlier than marked;
- decisions use field-level provenance and staleness;
- cumulative session features reset exactly as live code resets them;
- fills occur after decisions and respect order-book availability;
- duplicate events and reconnects cannot duplicate trades;
- the chosen result includes every fee and funding component;
- failed experiments remain in the experiment registry.

## Phase acceptance gate

Acceptance thresholds should be written before the final holdout is opened. At minimum, require:

- positive net performance over multiple chronological folds;
- no single fold, day, or trade explaining most profit;
- tolerable drawdown under configured risk limits;
- survival under conservative fee, latency, and slippage scenarios;
- stability under small parameter and start-time changes;
- enough independent decisions to make uncertainty useful;
- incremental value relative to declared benchmarks;
- a successful leakage/realism audit and reproducible report.

Passing this gate authorizes shadow decisions only. It does not authorize funded orders.
