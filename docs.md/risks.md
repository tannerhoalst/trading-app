1) Fix the unit consistency in sizing and impact costs (this is the #1 thing)

Right now:

Your policy chooses 
ut
u
t
	​

 (looks like “fractional exposure / leverage units”).

Kyle 
λt
λ
t
	​

 is in “return per contract” (if 
ΔCVD
ΔCVD is in contracts).

Your cost model uses 
λt(Δut)η
λ
t
	​

(Δu
t
	​

)
η
, but 
Δut
Δu
t
	​

 isn’t contracts, so the impact term’s units don’t line up.

What I’d change:

Convert action 
ut
u
t
	​

 into a target position in contracts (or USD notional) before applying costs.

Example structure:

Let contract notional per contract be 
nt
n
t
	​

 (depends on exchange contract spec; for linear perps it’s typically USD value; for inverse it depends on price).

Target notional: 
Nt=ut Wt
N
t
	​

=u
t
	​

W
t
	​

.

Target contracts: 
Qt=Nt/nt
Q
t
	​

=N
t
	​

/n
t
	​

.

Trade size in contracts: 
ΔQt=Qt−Qt−1
ΔQ
t
	​

=Q
t
	​

−Q
t−1
	​

.

Then costs become:

Fees: 
fee⋅∣ΔQt∣⋅nt
fee⋅∣ΔQ
t
	​

∣⋅n
t
	​


Spread: 
(spread/2)⋅∣ΔQt∣⋅nt
(spread/2)⋅∣ΔQ
t
	​

∣⋅n
t
	​


Impact: convert Kyle impact into expected slippage in returns, then into dollars:

If 
λ
λ estimates return impact per contract, an impact return estimate might be:

Δr(impact)≈λt ∣ΔQt∣η
Δr
(impact)
≈λ
t
	​

∣ΔQ
t
	​

∣
η

Then dollar impact:

Ct(impact)≈Wt⋅uexec⋅Δr(impact)
C
t
(impact)
	​

≈W
t
	​

⋅u
exec
	​

⋅Δr
(impact)

where 
uexec
u
exec
	​

 is the average exposure during the trade (or approximate with 
∣ΔQt∣nt/Wt
∣ΔQ
t
	​

∣n
t
	​

/W
t
	​

).

This one change will prevent a lot of “paper alpha” that is actually just a sizing mismatch.

2) Funding needs sign, timing, and realism

Funding is paid/received based on:

position direction (long vs short),

funding sign,

and the exchange’s funding schedule (often every 8 hours, sometimes more frequent).

Right now 
Ft→t+H
F
t→t+H
	​

 is a generic “percentage” cost. Make it:

Ft→t+H(ut)=∑τ∈(t,t+H]fundingτ⋅sign(ut)
F
t→t+H
	​

(u
t
	​

)=
τ∈(t,t+H]
∑
	​

funding
τ
	​

⋅sign(u
t
	​

)

and only apply at actual funding timestamps. Otherwise you’ll systematically misprice holding costs, especially for longer horizons like 
k=48
k=48 (4 hours).

3) Make Kyle impact estimation more robust (OLS will bite you)

Kyle via rolling covariance/variance is fine, but in crypto it gets wrecked by:

outliers (liquidation cascades),

periods where 
Var(ΔCVD)
Var(ΔCVD) is tiny,

regime shifts in tick size / fee tier / volatility.

Improvements:

Use an EWMA estimator instead of simple rolling (faster adaptation, less window-edge weirdness).

Add ridge to the denominator (you already have 
ε
ε, but consider a scale-aware ridge tied to typical 
ΔCVD
ΔCVD).

Consider a robust regression alternative (Huber / winsorized returns and flows).

Clamp 
λt
λ
t
	​

 and 
λt±
λ
t
±
	​

 to sane ranges, and explicitly treat “uninformative” periods as high-uncertainty rather than extreme liquidity.

Also: verify your directional definitions carefully. With 
ΔCVDt−=min⁡(ΔCVDt,0)
ΔCVD
t
−
	​

=min(ΔCVD
t
	​

,0), you’re mixing negative values into a variance term unless you consistently negate it. It can work, but it’s easy to slip a sign error and silently invert meaning.

4) The attacker-pressure map is the most creative part — but it’s also the least identifiable

You’re inferring liquidation/stop pressure without actual liquidation prints or per-trader leverage distribution, using:

OI builds 
Bt
B
t
	​

,

a probabilistic long/short attribution 
wt(long)=σ(κπtst)
w
t
(long)
	​

=σ(κπ
t
	​

s
t
	​

),

and a liquidation-distance kernel fitted from unwind mass 
Ut
U
t
	​

 weighted by move magnitude.

What can go wrong:

Ut
U
t
	​

 includes voluntary closing, hedging, and cross-exchange compression, not just forced unwinds.

Your “distance samples” 
Δt±
Δ
t
±
	​

 are just 5-min returns, not liquidation distances from entry.

The kernel may end up learning “typical move sizes during unwind regimes,” which is useful, but not what the variable claims to be (forced liquidation distance distribution).

Two practical upgrades:

Include liquidation prints if available (many venues publish liquidation streams; those are executed and pretty spoof-resistant). Even if incomplete, they’re a grounding signal. Use them both as features and to calibrate/validate 
L±
L
±
.

If you want to keep it inference-only, rename/reframe it as a “forced-flow susceptibility map” rather than “liquidation distance distribution,” and validate it by forward prediction: does high 
Lt,k−
L
t,k
−
	​

 actually predict higher probability of downside cascades at distance 
δk
δ
k
	​

?

Also consider a mixture kernel instead of a single log-normal. Crypto tail events often look multi-modal (normal churn vs panic cascades).

5) Avoid subtle look-ahead and timestamp mismatches

This is a classic silent killer in OI/funding/index data:

OI is sometimes updated less frequently or with delayed timestamps.

Mark/index are computed in ways that can “bleed” information depending on provider.

Funding rates may be published as “next funding estimate” vs “realized funding.”

Hardening steps:

Enforce “as-of” joins: every feature at bar close 
t
t must be the latest value strictly timestamped 
≤t
≤t.

Add a “staleness” feature: time since last OI update, time since last index update. Train the model to distrust stale values.

6) Your gating logic should depend on uncertainty, not just point estimates

Right now gating uses thresholds on 
F±
F
±
, 
ω±
ω
±
, and event probabilities. Add explicit uncertainty:

For the Skewed-t head, your model has 
σt,k
σ
t,k
	​

 and 
νt,k
ν
t,k
	​

. Use them.

Add a calibration/epistemic uncertainty proxy (ensembles, MC dropout, or just multiple seeds).

Then require stronger edge when uncertainty is high (wider “no-trade margin”).

Example:

Increase 
menter
m
enter
	​

 when 
σt,k
σ
t,k
	​

 is high or when OI is stale.

Tighten circuit breakers when predictive tails fatten (low 
ν
ν).

7) The forced-flow event labels need to be extremely carefully defined

This part can easily become “label leakage by design” because your label definition uses variables that are themselves close to the outcome (e.g., “large move + elevated 
Ut
U
t
	​

 + high 
λ
λ”).

Two tips:

Define labels purely from future path outcomes (what happened), not contemporaneous “explanations.”

Example: “down-cascade in horizon 
k
k” = price drops X%, MAE beyond threshold, with realized volume spike, etc. All future.

Use your “explanatory” variables (
Ut
U
t
	​

, 
λ
λ, 
ω
ω) only as inputs, not as part of the label definition.

Otherwise the model can learn “if 
Ut
U
t
	​

 is high now then label is 1,” which is tautological and won’t generalize.

8) Multi-timescale modeling: either add features or add resolution

You’re using 5-minute bars with horizons 15m / 1h / 4h. That’s coherent.

But your features mix microstructure (CVD, impact) with slower regime stuff (VWAP weekly bands). Two improvements:

Add a small set of 1-minute microstructure aggregates (even if the model runs on 5-min decisions). Things like:

last-5-min vs last-60-min impact,

volume acceleration,

CVD burstiness.

Or keep everything 5-min but include multi-scale deltas (you already do fast/slow z-scores; add fast-minus-slow as a feature for each core signal).

9) Make the “fragility” computation less brittle

Fragility:

Ft,k±=Lt,k±D~t,k±+ε
F
t,k
±
	​

=
D
t,k
±
	​

+ε
L
t,k
±
	​

	​


This is nice, but can explode when 
D~
D
 collapses.

Two stabilizers:

Use a soft cap: 
F←log⁡(1+F)
F←log(1+F) or 
tanh⁡
tanh transform before feeding to the model/controller.

Add a minimum effective depth floor tied to recent volume, not a tiny constant 
ε
ε. Otherwise one weird 
λ
λ estimate can dominate everything.

10) Live-trading reality checks you should bake into the spec

These are boring but they determine survivability:

Partial fills and order type assumptions (market vs limit; your costs assume market-like behavior).

Exchange downtime / ADL / risk limit changes (especially in perps).

Slippage during halts or fast markets is not well modeled by a smooth 
λ
λ.

Kill switch: max daily loss, max drawdown, max leverage, max trade frequency, and “data integrity failure” (stale OI/index).

Also: simulate “execution at 
t+1
t+1” is good. Add random latency jitter in backtests (a few seconds to a minute) to see if the edge survives.

A good build path (so you don’t drown in complexity)

If you want this to actually ship, I’d build in layers:

V0: No neural model. Just compute 
dt
d
t
	​

 (VWAP stretch), 
λ
λ, and a simplified fragility proxy. Trade a small rule-based mean-reversion strategy with strict circuit breakers. Prove your data and execution are solid.

V1: Add the return distribution head (even a simpler model than Mamba-2 at first). Use it only for sizing and “no-trade margin,” keep entry logic mostly rule-based.

V2: Add forced-flow event probabilities and gating.

V3: Only then do the full active-inference Monte Carlo controller.

This keeps you from spending months training a model before you’ve validated the plumbing and the core hypothesis.

Overall verdict

Conceptually: strong idea, especially the “defenders vs forced-flow attackers” framing with execution-derived liquidity and explicit tail risk.

Most important improvements:

make sizing/costs contract-consistent,

harden the attacker-pressure map (or rename it and validate it as a predictive object),

add uncertainty-aware gating and strict label hygiene,

and build it incrementally with tough walk-forward + latency/slippage stress tests.

If you want, paste just the sections you’re least confident about (I’d pick: the attacker pressure map and the cost model), and I’ll rewrite them into a more unit-consistent, backtest-safe form.