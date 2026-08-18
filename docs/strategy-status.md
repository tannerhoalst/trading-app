# Strategy implementation status

Source specification: `backend/pecker_dashboard.pdf`.
The active formulas, units, axes, and interpretation are documented in
[`indicators.md`](indicators.md).

The PDF combines several venues (Bitstamp spot, Bybit perpetuals, and Binance open interest).
This repository uses Binance for its spot/perpetual flow metrics and Bitstamp BTC/USD as the USD
reference for USD Premium. It is still not numerically equivalent to Pecker's original Bybit-based
cross-venue dashboard.

| Metric                   | Backend                                                                                                                                       | Frontend                                                             | Important caveat / next step                                                                                                                        |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| One-minute OHLCV         | Implemented                                                                                                                                   | Implemented                                                          | PDF calls for five-minute display; UI can aggregate to 5m                                                                                           |
| Tape speed               | Underlying perpetual trade count per candle                                                                                                   | Implemented with weekly history                                      | The configured trade stream counts each print; aggregate payload support derives the underlying count from first/last trade IDs                     |
| Perp/spot imbalance      | Three-hour activity-scaled opposing flow positioned against a causal five-day 5th/50th/95th-percentile baseline                               | Continuous extremity/opposition/activity/reversal confidence opacity | Uses Binance for both legs, not Bybit minus Bitstamp; same-direction flow contributes zero and startup warms the five-day baseline plus fast window |
| Leverage exhaustion      | Frontend-derived 15-minute price move plus OI contraction, ranked against five causal days and strengthened by direction-matched liquidations | Continuous blue/red spectrum in the former USD Premium pane          | Historical liquidation confirmation exists only where forced orders were locally observed; OI-only confidence is capped                             |
| USD premium              | Binance BTCUSDT perpetual / Bitstamp BTC/USD spot basis with a causal five-day percentile score                                               | Retained in protocol and storage; no primary pane                    | Cross-venue and cross-quote diagnostic, not a pure USD/USDT rate                                                                                    |
| Open interest            | Absolute live OI plus five-minute historical samples                                                                                          | Implemented with provenance                                          | Historical values are five-minute observations held forward; this is not the PDF's OI-delta display                                                 |
| Spot pressure            | Implemented and broadcast as USDT notional                                                                                                    | Dedicated visualization pending                                      | Weekly state and completed live minutes are persisted                                                                                               |
| Book balance             | Sequenced Binance spot depth plus REST snapshot                                                                                               | Dedicated visualization pending                                      | Uses configured depth band (5% by default); resyncs on sequence gaps                                                                                |
| Liquidation delta        | Forced-order filled quantity × price, signed by side                                                                                          | Used as confirmation in Leverage Exhaustion                          | BUY confirms upside short-covering pressure and SELL confirms downside long-deleveraging pressure; cumulative within the weekly dashboard session   |
| VWAP and deviation bands | Implemented                                                                                                                                   | Implemented                                                          | Current reset logic is Monday 13:30 UTC; clarify daylight-saving policy                                                                             |
| Order-book visualization | Not implemented                                                                                                                               | Not implemented                                                      | Requires a maintained depth book, throttled snapshots, and persistent-block rules                                                                   |
| Screenshot notification  | Not implemented                                                                                                                               | Dashboard is renderable                                              | Add a separate capture/notifier service after the dashboard is deterministic                                                                        |

## Recommended sequence

1. Add recorded replay fixtures for spot depth and liquidation events, including forced resync.
2. Finish open-interest health and expose stale/source status for every decision metric.
3. Measure depth memory, bandwidth, and CPU usage under a recorded peak-load fixture.
4. Add a headless screenshot worker with a stable viewport and explicit readiness signal.
5. Deliver images through a provider adapter (for example, a private bot or push service) with
   credentials supplied only through environment variables.

## Metric acceptance rule

A metric is complete only when it has a documented venue and formula, explicit units and reset
policy, invalid/stale-data behavior, a fixture-backed backend test, and a frontend rendering test
or deterministic screenshot.

## Cumulative metric lifecycle

The PDF defines the spot-pressure formula, cumulative liquidation delta, and the Monday 13:30 UTC
weekly VWAP reset. It does not explicitly define restart or stale-data behavior for spot pressure
and liquidation delta. The following rules are therefore repository policy, chosen to make the
dashboard deterministic; they are not additional claims about Pecker's original implementation.

- The configured `trading.vwap_session_start_utc` is the Monday UTC boundary for VWAP, spot
  pressure, and liquidation delta. The default is `13:30`. Crossing it resets both cumulative flow
  values and the spot-pressure volatility window.
- The backend atomically checkpoints cumulative flow state to `flow_metrics.v2.json` in
  `storage.data_dir` every ten seconds and during graceful shutdown. A restart in the same session
  restores the checkpoint. A checkpoint from another session, a future timestamp, an unsupported
  schema, or invalid numeric state is rejected. An abrupt power loss can discard at most the events
  since the most recent checkpoint.
- Startup does not replay spot-only storage into synchronized futures/spot analytics. Instead it
  pairs closed one-minute Binance futures and spot klines for the weekly session. Exchange trade
  count initializes tape speed; taker-buy and total quote volume initialize both CVD legs and perp
  imbalance; paired Binance-perpetual and Bitstamp BTC/USD closes initialize USD premium; five-minute history
  initializes absolute OI. Each field has explicit provenance. Completed live minute rows are
  appended locally and enrich the corresponding exchange row after restart, while unavailable
  event-only history stays blank. Checkpoint schema v2 intentionally rejects state created under
  the former asymmetric replay semantics.
- Spot pressure updates only after a valid spot trade when a valid best bid and ask are available.
  The UI marks it stale after 15 seconds without an update, and disconnected whenever the market
  WebSocket is disconnected. The last value remains visible but dimmed; it is never silently
  replaced with zero.
- Book balance follows the same 15-second active-feed timeout. The backend stops deriving it while
  a sequence gap is being repaired and resumes after a fresh REST snapshot plus buffered deltas.
- Liquidation events are naturally sparse. No event age can prove that feed is stale, so the UI
  reports `awaiting-event` until the first forced order and otherwise relies on futures/WebSocket
  connection health. It retains the cumulative value during periods with no liquidations.
