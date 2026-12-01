# Phase 2: features and model research

## Purpose

For the implemented BTC study, see the [BTC linear-leaf model guide](linear-leaf-gbdt.md).

This phase determines whether the collected market state contains a repeatable conditional
relationship with future returns, volatility, or execution outcomes. The output is a versioned
forecast or explicit strategy policy, not an order.

The research order is deliberately simple-to-complex. A complicated model must beat transparent
baselines under the same point-in-time data and validation process before it is retained.

## Point-in-time feature contract

For a decision timestamp \(t\), every feature must be computable solely from events with an
availability timestamp no later than \(t\). Exchange event time alone is insufficient when an event
arrived late.

Each feature row should include:

- `decision_time` and the last included `receive_time`;
- feature-set name and semantic version;
- lookback window and session/reset identity;
- input data manifest and quality summary;
- feature values plus explicit missingness/staleness flags;
- the earliest legal execution time after the decision;
- a stable row identifier used by predictions and backtests.

Training-only statistics such as scalers, winsorization bounds, and encoders must be fitted within
each training fold and applied unchanged to its validation/test fold.

## Candidate features for future studies

The [active BTC feature contract](linear-leaf-gbdt.md#what-the-model-sees-and-predicts) lists the inputs used in the current experiment. The ideas below are research candidates. Prefer relative changes, ratios, and trailing ranks when market size can vary.

### Price and volatility

- 1-, 5-, 15-, and 60-minute log returns;
- realized volatility and high-low range over multiple windows;
- distance from rolling VWAP in band standard deviations;
- distance from session high/low, POC, and value-area edges;
- breakout, rejection, and time-since-crossing state;
- day-of-week and market-session phase.

### Activity and flow

- changes in perp and spot CVD over fixed windows;
- perp-minus-spot aggressive-flow change and acceleration;
- price response per unit aggressive flow as a simple impact/toxicity proxy;

### Derivatives state

- absolute and percentage open-interest changes;
- Binance spot/perpetual basis in basis points;
- mark/index basis and funding rate;
- time until funding and estimated carry over the intended holding period;
- interaction of OI change with returns, flow, and liquidations;
- current USD Premium basis and its causal trailing rank.

### Order book and execution state

- spread and microprice;
- top-level and multi-band spot/perpetual imbalance;
- available notional at intended order size;
- depth slope and short-window additions/cancellations where reconstruction is sound;
- recent feed delay, depth resync, and staleness flags.

Frontend viewport normalizations must not be copied into the feature store. Recompute all rolling
statistics with a declared causal window. The Tape Speed background uses a causal 1,440-candle
cumulative perp-minus-spot z-score, followed by a display-only opacity transform with a +/-1
quiet region. Keep raw deltas, the z-score, and rendering opacity distinct; opacity is not a
probability. See the [indicator definition](../indicators.md#aggregate-cvd).

## Labels

Start with 5- and 15-minute forward log returns measured from the first legally executable price
after the decision. Retain both gross and conservative net labels:

$$
r_{t,h}=\log(P_{t+h}/P_{\mathrm{entry}}),
$$

$$
r^{\mathrm{net}}_{t,h}=r_{t,h}
-C_{\mathrm{fees}}-C_{\mathrm{spread}}-C_{\mathrm{slippage}}-C_{\mathrm{funding}}.
$$

Additional useful labels are future realized volatility, maximum favorable/adverse excursion,
limit-order fill probability, post-fill adverse selection, and event-based barrier outcomes.
Overlapping labels create dependent samples and must be handled explicitly during validation.

## First hypotheses

### Exhaustion versus continuation

Select events where price is unusually far from accepted value or exits a session/value-area
boundary. Test whether the next move is reversal or continuation after conditioning on:

- spot-led versus perp-led flow;
- rising or falling OI;
- premium/funding crowding;
- tape acceleration or deceleration;
- book liquidity and imbalance;
- liquidation impulses;
- volatility regime.

This should be formulated as one classification or conditional-return problem rather than two
hand-tuned strategies fitted after seeing their results.

### Delta-neutral basis and funding

Estimate the net carry from a hedged spot/perpetual position after funding, fees, spread, slippage,
capital usage, rebalance costs, and conservative exit assumptions. Exchange, margin, liquidation,
stablecoin, and legging risks remain even when BTC delta is approximately neutral.

## Model ladder

Evaluate models in this order:

1. always-flat and simple price-only benchmarks;
2. explicit threshold/event-study rules;
3. regularized linear, logistic, or robust regression;
4. gradient-boosted decision trees;
5. hidden-state/regime models;
6. state-space, mean-reversion, or point-process models;
7. small sequence models if the earlier models expose stable signal;
8. reinforcement learning only after a validated environment and primarily for execution.

Every retained model must provide deterministic inference, a serialized version, feature-schema
compatibility checks, and an explanation of how missing or stale inputs affect its output.

## Stochastic models

Stochastic calculus should model distributions and controls rather than promise a deterministic
future price.

### Ornstein-Uhlenbeck residual

For a residual \(X_t\), such as a comparable-quote spot/perpetual basis:

$$
dX_t=\kappa(\theta-X_t)dt+\sigma dW_t,
\qquad
t_{1/2}=\frac{\ln 2}{\kappa}.
$$

Use it only after testing that the residual is stable enough for the selected window. Parameters,
half-life, entry/exit thresholds, and after-cost results must remain plausible across walk-forward
folds. Raw BTC price should not be assumed mean-reverting by default.

### State-space fair value

A Kalman or robust state-space model can treat fair value as latent and spot, perp, VWAP, premium,
and flow as noisy observations. Its innovations can become forecast features, while uncertainty can
reduce position size or prevent trading.

### Hidden regimes

A hidden Markov or change-point model can separate trending, reverting, high-volatility, and
liquidation regimes. Regime probabilities must be filtered using current and past observations;
smoothed states that use future observations are analysis-only and cannot drive a backtest.

### Hawkes and jump models

Hawkes point processes can model clustered trades or liquidations. Jump/stochastic-volatility
models are initially more useful for scenario generation and risk limits than for predicting return
direction.

## Experiment registry

Each experiment must record:

- a human-written hypothesis entered before test results are inspected;
- dataset, feature, label, cost, and model versions;
- training/validation/test bounds;
- parameters and random seeds;
- benchmark and evaluation metrics;
- all tried variants, including failures;
- code revision and reproducible command;
- artifacts, predictions, and final disposition.

This registry is required to measure multiple-testing and selection bias honestly.

## Phase acceptance gate

Phase 2 is complete when at least one simple, reproducible model improves on preregistered
benchmarks on unseen chronological data before costs, has stable feature semantics, and produces no
orders. It advances to Phase 3 for after-cost evaluation; it is not yet considered tradable.
