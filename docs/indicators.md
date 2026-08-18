# Indicator Reference

This document describes the indicators that are active in the Bitcoin Market Observatory. It is
an implementation reference: the formulas, units, data sources, pane scaling, aggregation rules,
and lifecycle notes below match the current code rather than a generic textbook version of an
indicator.

Equations use standard Markdown LaTeX delimiters and render in the Visual Studio Code Markdown
preview (`Ctrl+Shift+V`).

The design is based on [`backend/pecker_dashboard.pdf`](../backend/pecker_dashboard.pdf), with two
important changes:

- The original specification combines Bitstamp spot, Bybit perpetuals, and Binance open interest.
  This application uses Binance BTCUSDT spot and perpetual data for its flow metrics, Bitstamp
  BTC/USD spot as a retained USD-premium diagnostic, and Binance open interest.
- The original specification describes an open-interest delta. The current chart plots the
  absolute Binance open-interest level in the perp/spot pane and derives a separate 15-minute OI
  contraction in the Leverage Exhaustion pane.

No indicator is a trade instruction by itself. Each describes a different part of market state:
price location, executed activity, aggressive flow, positioning, or derivatives basis.

## Common conventions

### Base interval and displayed timeframe

The backend creates one-minute observations. The default frontend timeframe is five minutes. When
the frontend displays a larger interval:

| Field                    | Aggregation rule                                 |
| ------------------------ | ------------------------------------------------ |
| Price                    | First open, highest high, lowest low, last close |
| Quote volume             | Sum                                              |
| Tape speed               | Sum of the constituent one-minute trade counts   |
| Deviation bands          | Last observation in the interval                 |
| Perp/spot flow imbalance | Last closed five-minute reversal signal          |
| Open interest            | Last available observation                       |
| USD premium              | Last available observation                       |
| Leverage exhaustion      | Recomputed from the displayed bars               |

An unavailable observation remains missing. The application does not turn missing history into a
zero, because zero is a valid and materially different market value.

### Weekly dashboard session

Session-based indicators use the most recent Monday at
`trading.vwap_session_start_utc`. The configured default is `13:30` UTC. This is a fixed UTC rule;
it does not automatically move with New York daylight-saving time.

### Provenance

Historical values are filled only when Binance publishes enough information to calculate them
without estimation:

| Metric                    | Historical source                                     |
| ------------------------- | ----------------------------------------------------- |
| Price and deviation bands | One-minute BTCUSDT perpetual klines                   |
| Tape speed                | Perpetual kline trade count                           |
| Perp/spot flow imbalance  | Paired one-minute perpetual and spot klines           |
| Open interest             | Binance five-minute open-interest history             |
| USD premium               | Paired Binance perpetual and Bitstamp BTC/USD closes  |
| Forced liquidations       | Locally observed Binance perpetual forced orders only |
| Volume profile            | Executed BTCUSDT perpetual aggregate trades           |

Locally persisted live observations can enrich those exchange records after a restart. Every
historical row carries per-field provenance so that unavailable data can remain blank.

## Deviation bands

### What they measure

The deviation-band overlay measures where the BTCUSDT perpetual price is trading relative to the
quote-volume-weighted distribution of price since the weekly session began. It is an anchored VWAP
with inner and outer dispersion bands, not a rolling Bollinger Band.

### Formula

For one-minute candle $i$, define:

$$
\begin{aligned}
P_{\mathrm{typ},i} &= \frac{H_i + L_i + C_i}{3} \\
w_i &= Q_i
\end{aligned}
$$

where $H_i$, $L_i$, and $C_i$ are the candle's high, low, and close, and $Q_i$ is
its quote volume.

For all candles from the weekly session anchor through candle $t$:

$$
\operatorname{VWAP}_t =
\frac{\displaystyle\sum_{i=1}^{t} P_{\mathrm{typ},i} w_i}
     {\displaystyle\sum_{i=1}^{t} w_i}
$$

$$
\begin{aligned}
\operatorname{Var}_t
&= \frac{\displaystyle\sum_{i=1}^{t} P_{\mathrm{typ},i}^{2} w_i}
         {\displaystyle\sum_{i=1}^{t} w_i}
   - \operatorname{VWAP}_t^{2} \\
\sigma_t &= \sqrt{\max\!\left(\operatorname{Var}_t, 0\right)}
\end{aligned}
$$

With the configured multiplier $m = 2.5$:

$$
\begin{aligned}
B_{\mathrm{outer},t}^{+} &= \operatorname{VWAP}_t + 2.5\sigma_t \\
B_{\mathrm{outer},t}^{-} &= \operatorname{VWAP}_t - 2.5\sigma_t \\
B_{\mathrm{inner},t}^{+} &= \operatorname{VWAP}_t + 1.25\sigma_t \\
B_{\mathrm{inner},t}^{-} &= \operatorname{VWAP}_t - 1.25\sigma_t
\end{aligned}
$$

All values are BTCUSDT price levels in USDT.

### Interpretation

- VWAP is the session's quote-volume-weighted center of traded price.
- Price above VWAP is trading above that session center; price below it is trading below it.
- The inner and outer bands describe increasing distance from the session center in units of the
  weighted standard deviation of typical price.
- Repeated trading near a band suggests acceptance at that location. A brief excursion and return
  suggests rejection. Neither behavior is a mechanical reversal signal.

The $2.5\sigma$ label does not imply a normal distribution or a specific probability of reversal.
The calculation is performed on cumulative, volume-weighted candle prices, not independent normal
returns.

### Lifecycle and limitations

- The calculation resets at the configured weekly session boundary.
- A five-minute bar displays the band state at the end of that five-minute interval.
- The current overlay implements the PDF's anchored VWAP and its midpoint bands. The separate
  high/low VWMA $b_1$ and $b_2$ construction mentioned in the PDF is not implemented.

### Independent anchored-VWAP signals

The red sell VWAP and teal buy VWAP are independent experimental overlays. They do not change,
replace, recolor, or use the ordinary gray deviation bands. Anchor selection uses closed display
candles only and resets with the weekly chart session.

Both colors initialize at the first valid closed candle. After initialization, a strictly higher
session-record close replaces only the red anchor, while a strictly lower session-record close
replaces only the teal anchor:

$$
\begin{aligned}
a_t^{\mathrm{red}} &= \underset{0\leq i\leq t}{\operatorname{arg\,max}}\; C_i, \\
a_t^{\mathrm{teal}} &= \underset{0\leq i\leq t}{\operatorname{arg\,min}}\; C_i.
\end{aligned}
$$

Equal closes do not replace an anchor. A new record takes effect immediately after that display
candle closes; there is no z-score, fixed-percentage threshold, deviation-band gate, pivot delay,
or re-entry confirmation. Because the calculation runs on display candles, changing timeframe can
change which candle owns a record close.

The currently forming display candle contributes its volume and high/low source to both active
VWAP values, but it cannot replace either record anchor until it closes.

After anchor $a$ is selected, red uses candle highs and teal uses candle lows in the same
volume-weighted anchored calculation:

$$
\begin{aligned}
P_i^{\mathrm{red}} &= H_i, &
\operatorname{AVWAP}^{\mathrm{red}}_{a,t}
&= \frac{\displaystyle\sum_{i=a}^{t}P_i^{\mathrm{red}}w_i}
         {\displaystyle\sum_{i=a}^{t}w_i}, \\
P_i^{\mathrm{teal}} &= L_i, &
\operatorname{AVWAP}^{\mathrm{teal}}_{a,t}
&= \frac{\displaystyle\sum_{i=a}^{t}P_i^{\mathrm{teal}}w_i}
         {\displaystyle\sum_{i=a}^{t}w_i}.
\end{aligned}
$$

- Exactly one red and one teal VWAP are active after initialization. They update independently.
- A new record-high close replaces only the previous red anchor. The teal anchor is unchanged.
- A new record-low close replaces only the previous teal anchor. The red anchor is unchanged.
- Prefix sums of $w_i$, $P_i^{\mathrm{red}}w_i$, and $P_i^{\mathrm{teal}}w_i$ reconstruct each
  retroactive anchor without rescanning its history for every candle.
- Only the currently active record anchor and its line are drawn for each color; previous
  same-color lines and markers are replaced.
- Closed-candle record selection is causal and does not use future data. Once a candle closes, its
  record status does not change.
- Zero-volume candles and candles with invalid closes are ignored. If the first chart candle is
  invalid, both colors initialize at the first subsequent valid closed candle.

The intended interpretation is contextual rather than mechanically executable: price above the
red line is extended beyond the active sell reference, while price below the teal line is discounted
beyond the active buy reference. The region between them is neutral with respect to these overlays.

These markers provide experimental location and reversion context. They do not place a trade or
assert that every statistically large excursion will reverse.

## Volume profile

### What it measures

The volume profile measures where quote notional actually traded in the BTCUSDT USDT-margined
perpetual during the loaded weekly chart session. Spot trades are deliberately excluded.

### Formula

Each executed perpetual trade contributes:

$$
\begin{aligned}
N_j &= P_j q_j \\
k_j &= \left\lfloor \frac{P_j}{\Delta P} \right\rfloor
\end{aligned}
$$

where $P_j$ is execution price, $q_j$ is executed BTC quantity, $N_j$ is quote
notional, and $\Delta P$ is the configured bin size.

The configured default `bin_size` is $50\ \mathrm{USDT}$. A bin is displayed at its midpoint:

$$
\begin{aligned}
P_k^{\mathrm{mid}} &= \left(k + \frac{1}{2}\right)\Delta P \\
V_k &= \sum_{j:\,k_j=k} N_j
\end{aligned}
$$

The point of control, or POC, is the price bin with the most quote notional.

The value area starts at the POC and expands contiguously. At each step it adds the adjacent upper
or lower bin with more quote notional until it contains at least the configured percentage of the
profile's total quote notional. The default is $70\%$.

### Display

- Grey bins are outside the value area.
- Blue bins are inside the value area.
- The brighter blue bin and horizontal guide identify the POC.
- Bar width is relative to the largest visible profile bin. Zooming the price axis can therefore
  change the displayed width scale, but it does not change the underlying bin volumes.

### Interpretation

- The POC is the session price area with the greatest executed notional.
- The value area is the contiguous high-participation region around the POC.
- Thin regions are prices through which comparatively little notional traded.

These are descriptions of past acceptance and participation. They are not guaranteed support or
resistance levels.

### Lifecycle and limitations

- The profile resets at the weekly session boundary.
- It describes the loaded weekly session, not only the currently visible viewport.
- Startup restores its checkpoint and backfills missing executed trades from Binance. While that
  process is running, the chart labels it as a building profile.
- The profile uses exact aggregate-trade price and quantity. It never distributes candle volume
  across an assumed price range.

## US session range

### What it measures

The `US Session Range` overlay outlines the observed BTCUSDT perpetual high and low during regular
U.S. cash-market hours. A session contains weekday candles whose opening timestamps fall within
$09{:}30$ inclusive and $16{:}00$ exclusive in `America/New_York`.

For New York trading date $d$, let $\mathcal{S}_d$ be those displayed candles. The rectangle is
defined by:

$$
\begin{aligned}
t_d^{\mathrm{left}} &= 09{:}30\ \mathrm{ET}, &
t_d^{\mathrm{right}} &= 16{:}00\ \mathrm{ET}, \\
H_d &= \max_{i\in\mathcal{S}_d} H_i, &
L_d &= \min_{i\in\mathcal{S}_d} L_i.
\end{aligned}
$$

The left and right edges represent the session time boundaries. The upper and lower edges represent
$H_d$ and $L_d$. The active day's range expands when a newly observed candle makes a higher high or
lower low.

### Lifecycle and interpretation

- New York time is resolved with an IANA timezone, so the UTC boundaries move correctly across
  daylight-saving transitions.
- Saturdays, Sundays, premarket candles, and candles opening at or after $16{:}00$ ET are excluded.
- The calculation uses the chart's displayed OHLC candles. It introduces no synthetic market data
  and requires no additional backend feed.
- Completed boxes remain attached to their historical sessions while those candles are loaded.
- The overlay is contextual: the completed range can help identify acceptance, breakouts, failed
  breakouts, and later interaction with a prior U.S. session's extremes. It is not an entry signal
  by itself.

## Tape speed

### What it measures

Tape speed is the number of underlying BTCUSDT perpetual executions in each displayed candle. It
measures transaction activity, not traded notional and not price direction.

For a one-minute candle:

$$
T_t = \#\left\{\text{BTCUSDT perpetual trade prints in minute } t\right\}
$$

For a five-minute candle:

$$
T_t^{(5\mathrm{m})} = \sum_{i=0}^{4} T_{t+i}^{(1\mathrm{m})}
$$

Historical counts come directly from the Binance perpetual kline `number of trades` field. Live
counts come from the perpetual trade stream.

### Pane and axis

The yellow line is scaled between the minimum and maximum tape count in the visible viewport. The
right-hand axis and current-value box show the raw number of trades.

The dashed center guide is only the midpoint of the current visible range. It is not a universal
definition of fast tape, an average, or a buy/sell boundary. Panning or zooming can change the
vertical position of the same raw count because the visible comparison window changes.

### Interpretation

- A high reading means executions are arriving more densely than elsewhere in the visible window.
- A low reading means fewer executions.
- High tape with a large price move suggests active price discovery.
- High tape with little price movement can suggest two-sided absorption, but order-flow and price
  context are required to distinguish it from ordinary churn.

One market order may execute against multiple resting orders and create multiple prints. Tape speed
therefore measures matching activity, not the number of traders or orders submitted.

### Lifecycle and limitations

Tape speed resets every candle; it is not cumulative. Missing exchange history remains blank. Its
visual scale is viewport-relative, while its axis remains in raw trade counts.

## Perp/spot flow imbalance

### What it measures

The colored background in the `Perp–Spot Reversal / OI` pane is a sparse contrarian-flow signal.
It looks for aggressive Binance BTCUSDT perpetual flow opposing Binance BTCUSDT spot flow, measures
the recent state against a causal five-day baseline, and emits color only when a genuine tail state
begins unwinding. It is intentionally not a continuously colored trend or regime display.

One-minute paired observations are consolidated into configured five-minute bars. For venue $v$
and bar $t$, let $Q_{v,t}$ be total quote volume and $Q_{v,t}^{\mathrm{buy}}$ be taker-buy quote
volume. Signed aggressive flow and pressure are:

$$
\begin{aligned}
\Delta_{v,t}
&= 2Q_{v,t}^{\mathrm{buy}} - Q_{v,t}, \\
P_{v,t} &= \frac{\Delta_{v,t}}{Q_{v,t}}.
\end{aligned}
$$

Each venue has its own causal activity scale $A_{v,t}$: the median positive five-minute quote volume
over the preceding 1,440 bars, or five days by default. This prevents the structurally larger
perpetual venue from dominating merely because it trades more notional.

The genuine-opposition weight is:

$$
O_t = \max\!\left(
0,
\frac{-2P_{\mathrm{perp},t}P_{\mathrm{spot},t}}
     {P_{\mathrm{perp},t}^{2}+P_{\mathrm{spot},t}^{2}}
\right),
$$

with $O_t=0$ when the denominator is zero. It is zero whenever both venues lean in the same
direction, approaches one for balanced opposing pressure, and becomes small when one opposing leg
is weak. Unequal selling on both venues can therefore no longer create a blue reversal setup.

The activity-scaled opposing-flow increment and fast state are:

$$
\begin{aligned}
X_t &= \frac{O_t}{2}
\left(
\frac{\Delta_{\mathrm{perp},t}}{A_{\mathrm{perp},t}}
-\frac{\Delta_{\mathrm{spot},t}}{A_{\mathrm{spot},t}}
\right), \\
F_t &= \sum_{i=t-35}^{t}X_i.
\end{aligned}
$$

The default fast window is 36 five-minute bars, or three hours. Because the scale is based on
typical venue activity, quiet bars contribute less without a separate volume gate.
`perp_imbalance` and live `value` carry $F_t$.

The backend positions $F_t$ against its prior causal five-day history. Let $q_{05,t}$, $q_{50,t}$,
and $q_{95,t}$ be the trailing 5th percentile, median, and 95th percentile of the fast state:

$$
I_t = \operatorname{clamp}\!\left(
\begin{cases}
\dfrac{F_t-q_{50,t}}{q_{95,t}-q_{50,t}}, & F_t \ge q_{50,t}, \\
\dfrac{F_t-q_{50,t}}{q_{50,t}-q_{05,t}}, & F_t < q_{50,t},
\end{cases}
 -1,1\right).
$$

At least 288 prior fast-state observations, or one day of five-minute bars, are required. The
applicable percentile range must also be non-zero. The five-day startup warmup normally satisfies
this requirement before the active chart session begins.

There are no binary tail, turn, or persistence triggers and no time-decay envelope. Every closed
bar receives four continuously valued evidence components. First, actual flow direction is kept
separate from percentile direction:

$$
D_t = \tanh\!\left(\frac{2F_t}{\max(|q_{05,t}|,|q_{95,t}|)}\right).
$$

The signed product $I_tD_t$ is large only when relative extremity agrees with the actual sign of
the fast opposing-flow state. Its fuzzy extremity membership is

$$
E_t = \sigma\!\left(10(I_tD_t-0.65)\right),
\qquad \sigma(x)=\frac{1}{1+e^{-x}}.
$$

For each fast-window bar, activity quality is

$$
a_i=\operatorname{clamp}\!\left(
\min\!\left(\frac{Q_{\mathrm{perp},i}}{A_{\mathrm{perp},i}},
           \frac{Q_{\mathrm{spot},i}}{A_{\mathrm{spot},i}}\right),0,1\right).
$$

$\bar O_t$ and $\bar A_t$ are the simple means of opposition $O_i$ and activity quality $a_i$
over the current three-hour fast window. Thus one noisy bar cannot create full confidence, while
same-direction bars progressively reduce opposition quality.

Reversal quality uses the current three-bar, or 15-minute, movement of $F_t$. Let $M_{95,t}$ be the
trailing 95th percentile of absolute three-bar fast-state changes:

$$
R_t=\sigma\!\left(
5\frac{-D_t(F_t-F_{t-3})}{M_{95,t}}
\right).
$$

Moving toward neutral raises $R_t$, a flat state maps near `0.5`, and renewed extension lowers it.
The final signed confidence spectrum is the weighted geometric combination

$$
S_t=D_t
E_t^{0.40}
\bar O_t^{0.25}
R_t^{0.25}
\bar A_t^{0.10}.
$$

`relative_perp_imbalance` and live `normalized_score` carry $S_t$. It is recomputed entirely from
current causal evidence on every bar; no previous display opacity is carried forward.

The frontend renders reversal confidence with maximum opacity $\alpha_{\max}=0.78$:

$$
\begin{aligned}
u_t &= \lvert S_t\rvert^2, \\
\alpha_t &= \alpha_{\max}u_t.
\end{aligned}
$$

Weak or contradictory evidence stays near black. The region brightens when the current flow state
becomes more extreme, more genuinely opposed, more active, or more strongly reversing. It fades
only because those inputs weaken—not because a timer expires.

### Pane and axis

- Blue is continuous confidence in a negative three-hour opposing-flow reversal—perp selling
  against spot buying. It is a potential long-reversal region.
- Red is continuous confidence in a positive reversal—perp buying against spot selling. It is a
  potential short-reversal region.
- Saturation represents the current four-component evidence spectrum, not elapsed episode time.

This background does not use the pane's right-hand numerical axis. That axis belongs to the white
open-interest line.

### Interpretation

Blue and red are reversal candidates, not guarantees. The spectrum can remain faint while a setup
develops and strengthen as flow turns, but it does not require price confirmation. Trend
continuation remains possible; price structure, tape speed, premium, and open interest should be
used for confirmation.

### Lifecycle and limitations

- The backend state changes on closed configured flow bars. Five-minute and larger frontend bars
  use the final observation; they do not sum raw states or normalized scores.
- Historical reconstruction requires a spot and perpetual kline with the same minute. If the pair
  is unavailable, the imbalance is unavailable rather than fabricated.
- This is a same-exchange Binance proxy. Pecker's original specification used Bybit perpetual flow
  minus Bitstamp spot flow and literal min/max normalization over 1,440 five-minute bars. This
  implementation intentionally adds activity normalization, true-opposition weighting, a fast
  window, robust tails, and reversal confirmation.
- Startup fetches the five-day baseline plus the three-hour fast window before the active weekly
  chart boundary, warms the state causally, and emits only rows belonging to the chart session.
  State does not reset at the weekly dashboard boundary; observations expire by time.

## Open interest

### What it measures

The white line in the `Perp Imbalance / OI` pane is the absolute open-interest level returned by
Binance for BTCUSDT perpetual futures. For this symbol, the application displays the
`sumOpenInterest` or live `openInterest` value as BTC contract quantity.

Open interest is the amount of outstanding derivative exposure, not directional net positioning.
Every open contract has both a long and a short, so the level alone cannot tell which side is
correct or whether traders are net bullish.

### Data and display

- Historical observations come directly from Binance's five-minute open-interest history endpoint.
- The latest known five-minute observation is held forward across intervening one-minute candles.
  This is a carry-forward of a real observation, not an invented one-minute measurement.
- Minutes before the first returned sample remain blank.
- Live open interest is polled every five seconds.
- The white line uses a padded minimum-to-maximum scale over the visible window. The right-hand axis
  and cursor readout show the absolute OI level, not the colored flow imbalance.

### Interpretation

The most useful reading combines the change in OI with price and flow:

| Price   | Open interest | Plausible structural reading                                                  |
| ------- | ------------- | ----------------------------------------------------------------------------- |
| Rising  | Rising        | New exposure is entering during the advance                                   |
| Falling | Rising        | New exposure is entering during the decline                                   |
| Rising  | Falling       | Positions are closing during the advance; short covering is one possibility   |
| Falling | Falling       | Positions are closing during the decline; long liquidation is one possibility |

These are hypotheses, not identities. OI does not reveal the initiating side, leverage, or trader
type.

### Lifecycle and limitations

Open interest is a level and does not reset at the weekly dashboard boundary. The chart limits its
display to the loaded session. Binance's historical endpoint is coarser than the one-minute chart,
which is why the line can begin after the earliest price candle or remain flat between five-minute
samples.

The current implementation differs from the PDF's cumulative OI-delta concept:

$$
\begin{aligned}
\text{PDF concept:}\quad \Delta \operatorname{OI}_t
&= \operatorname{OI}_t - \operatorname{OI}_{t-1} \\
\text{Current chart:}\quad y_t &= \operatorname{OI}_t
\end{aligned}
$$

That distinction should remain explicit unless the pane is later changed to plot delta.

## Leverage exhaustion

### What it measures

The bottom `Leverage Exhaustion (15m / 5d)` pane looks for price displacement occurring while
Binance BTCUSDT perpetual open interest contracts. This separates position closing from the
new-exposure cases in which price and OI expand together. Direction-matched forced liquidations
raise confidence when locally observed event history is available.

For each displayed bar $t$, use the most recent bar $j$ at least 15 minutes earlier:

$$
\begin{aligned}
r_t &= \log\left(\frac{P_t}{P_j}\right), \\
o_t &= \log\left(\frac{OI_t}{OI_j}\right), \\
d_t &= \max(0,-o_t).
\end{aligned}
$$

$|r_t|$ is the 15-minute price displacement and $d_t$ is OI contraction. Expanding or unchanged
OI has $d_t=0$ and does not create a leverage-exhaustion signal, even during a large price move.

### Causal normalization

Price displacement and OI contraction are ranked separately against observations strictly before
$t$ in a trailing five-day window. Both percentile gates begin opening at the 65th percentile and
reach one at the trailing maximum using a smoothstep curve. Absolute-magnitude gates prevent a
quiet regime from making trivial changes look extreme:

- price displacement begins at 8 basis points and reaches full magnitude at 35 basis points;
- OI contraction begins at `0.01%` and reaches full magnitude at `0.12%`.

The base evidence is the geometric mean of the price and OI gates:

$$
B_t = \sqrt{E_{price,t}E_{OI,t}}.
$$

The score remains unavailable until at least 20 prior observations exist. All ranks are causal;
the current observation is inserted into the baseline only after its own score is calculated.

### Liquidation confirmation and sign

The indicator reads the cumulative forced-order totals over the same 15-minute interval:

- an advance uses BUY forced orders, which are consistent with short positions being closed;
- a decline uses SELL forced orders, which are consistent with long positions being closed.

Direction-matched liquidation notional is divided by interval perpetual quote volume and ranked
against its causal five-day history. An absolute smoothstep from `0.05%` to `2%` of interval
volume also lets the first locally observed event register before enough liquidation samples exist.
Without historical liquidation coverage, OI-plus-price evidence can reach 72% of maximum. An
observed interval with no forced order caps it at 62%. An unusually large matching liquidation
raises the confirmation multiplier toward one. This prevents missing event history from being
silently interpreted as a real zero while reserving maximum saturation for directly observed
forced flow.

A small continuous turning multiplier rises from `0.82` toward `1.0` when the same-direction base
impulse has begun fading. It is a confidence weight, not a binary trigger or a timer. The final
signed score is:

$$
L_t = \operatorname{sign}(r_t) B_t C_{liq,t} C_{turn,t}, \qquad L_t\in[-1,1].
$$

### Pane and interpretation

- Blue/negative means price fell while OI contracted: a potential long-deleveraging exhaustion
  and bullish mean-reversion candidate.
- Red/positive means price rose while OI contracted: a potential short-covering exhaustion and
  bearish mean-reversion candidate.
- Near black means the move is ordinary, OI is not contracting, or the evidence is contradictory.
- The white line is the continuous score. Colored columns extend from zero with opacity increasing
  quadratically with score magnitude.
- The current-value box reports color, score magnitude, 15-minute OI change, and `LIQ` when a
  direction-matched liquidation is unusually large.

The strongest reversal context is agreement between this pane and the perp/spot reversal
background. Disagreement is useful information and should reduce confidence. Falling OI does not
prove liquidation, and short covering or long deleveraging can continue farther than expected, so
the pane remains a reversal candidate rather than a trade instruction.

### Lifecycle and limitations

- The calculation is frontend-derived from protocol fields already carried by historical and live
  rows; it does not add a synthetic backend metric or change WebSocket schema v7.
- Historical OI is sampled every five minutes and held forward between real observations.
- Forced-order data begins when the application observes a Binance futures stream and is persisted
  in completed local minute rows. Exchange-reconstructed history without those events remains
  explicitly unavailable.
- At timeframes larger than 15 minutes, the preceding displayed bar becomes the effective price/OI
  comparison point. The default and intended view is five-minute candles.

## USD premium (retained diagnostic, not charted)

### What it measures

The retained USD Premium series compares Binance BTCUSDT perpetual price with Bitstamp BTC/USD spot price.
It is a cross-venue, cross-quote dislocation measure intended to approximate the “USD prem” concept
in the source dashboard. It is not Binance mark price minus index price, and it is not a pure
measurement of the USD/USDT exchange rate.

Let $F_t$ be the Binance BTCUSDT perpetual price and $U_t$ the synchronized Bitstamp BTC/USD spot
price. The raw observation is:

$$
b_t = \left(\frac{F_t}{U_t} - 1\right)10{,}000
\quad \mathrm{bp}
$$

One basis point is $0.01\%$. For example, if Bitstamp BTC/USD is $100{,}000$ and the Binance
perpetual is $99{,}920$:

$$
\left(\frac{99{,}920}{100{,}000} - 1\right)10{,}000 = -8.0\ \mathrm{bp}
$$

Historical observations pair exact one-minute candle-open timestamps and use each venue's closed
candle. Live observations use the latest Binance perpetual trade and Bitstamp ticker observation.
If either price is missing or more than 30 seconds stale, the backend skips the sample.

### What the center line means

The normalized position is a trailing percentile, so its center means that the current raw basis is at
the median of the observations available in the trailing five-day window. It does not mean raw
price parity. Raw parity is still:

$$
F_t = U_t
$$

- Above the center means the current cross-venue basis is high relative to its own recent regime.
- Below the center means it is low relative to its own recent regime.
- The raw basis-point value determines whether $F_t$ is literally above or below $U_t$. A positive
  raw basis can still rank below the center if it is low relative to the last five days.

### Normalized scale

Let $\mathcal{W}_t$ contain all observed raw basis values from the preceding
`trading.usd_premium_window_minutes` through $t$, including the current observation. The default
window is 7,200 minutes, or five days. For $n_t = |\mathcal{W}_t|$, define a tie-aware empirical
rank:

$$
\begin{aligned}
r_t &= \frac{N_{<}(b_t) + \tfrac{1}{2}\left(N_{=}(b_t)-1\right)}{n_t-1} \\
s_t &= 2r_t - 1
\end{aligned}
$$

Here $N_{<}(b_t)$ counts window observations strictly below $b_t$, and $N_{=}(b_t)$ counts
observations equal to it. The score remains neutral at $s_t=0$ until
`trading.usd_premium_min_samples` observations are available; the default minimum is 20.

The retained normalized score maps:

| Position      | Trailing percentile |
| ------------- | ------------------- |
| Top           | $100\%$             |
| Upper quarter | $75\%$              |
| Center        | $50\%$              |
| Lower quarter | $25\%$              |
| Bottom        | $0\%$               |

This transformation uses only observations at or before $t$, so historical scores do not use future
data. The normalized score is a relative presentation scale, not a probability, z-score, or trade
signal. The primary dashboard no longer assigns this series a pane, but the backend continues to
publish and persist the raw and normalized values for diagnostics and future comparisons.

### Historical and live provenance

- Historical values pair Binance BTCUSDT perpetual and Bitstamp BTC/USD one-minute closes at the
  same timestamp. They are marked `usd_premium_history`.
- Live values use the latest Binance perpetual trade with Bitstamp's public BTC/USD ticker, polled
  at the configured interval. They are marked `usd_premium_live`.

Both use the same ratio, basis-point units, and sign convention. Closed-candle history and
asynchronous live last prices can differ slightly at their transition, so provenance remains
explicit.

### Interpretation

- A high percentile says the Binance perpetual is rich relative to the recent cross-venue regime.
- A low percentile says it is cheap relative to that regime.
- A large absolute reading is more informative when OI is increasing, tape is active, and
  perp/spot flow confirms that leveraged activity is driving the move.
- The raw value combines perpetual basis, USDT-versus-USD quote effects, venue microstructure, and
  asynchronous last-price noise. It is not a clean causal decomposition of any one component.

The indicator measures relative derivatives pricing; it does not by itself identify the fair entry
price or predict mean reversion.

## Reading the indicators together

The indicators are most useful as a state decomposition:

| Question                                                        | Indicator                |
| --------------------------------------------------------------- | ------------------------ |
| Where is price relative to the session's accepted distribution? | VWAP and deviation bands |
| At which prices did the most notional execute?                  | Volume profile           |
| How active is matching right now?                               | Tape speed               |
| Is aggressive flow being led by perps or spot?                  | Perp/spot flow imbalance |
| Is outstanding derivatives exposure expanding or contracting?   | Open interest over time  |
| Is a price move closing leverage and beginning to exhaust?      | Leverage exhaustion      |

A coherent reading should state observations before conclusions. For example: “price is above the
outer VWAP band, tape is high relative to the visible window, perp-dominant flow is strengthening,
OI is falling, and blue leverage exhaustion is strengthening.” Whether that is a finished flush or
continued deleveraging still depends on what price does next; the dashboard makes the state legible
rather than deciding the trade.

## Authoritative references

- [`backend/pecker_dashboard.pdf`](../backend/pecker_dashboard.pdf) — original project strategy
  specification.
- [Binance USDⓈ-M Futures: kline data](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data#klinecandlestick-data)
  — OHLC, quote volume, trade count, and taker-buy quote-volume fields.
- [Binance USDⓈ-M Futures: open-interest statistics](https://developers.binance.com/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data#open-interest-statistics)
  — historical `sumOpenInterest` observations.
- [Bitstamp API: OHLC and ticker endpoints](https://www.bitstamp.net/api/)
  — BTC/USD closed-candle history and live last price.
- [`backend/docs/contracts.md`](../backend/docs/contracts.md) — the versioned backend payload and
  lifecycle contract used by the frontend.
