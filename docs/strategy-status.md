# Strategy implementation status

Source specification: `backend/pecker_dashboard.pdf`.

The PDF combines several venues (Bitstamp spot, Bybit perpetuals, and Binance open interest).
This repository currently uses Binance for both spot and perpetual data. The resulting metrics
are useful single-venue proxies, but they are not numerically equivalent to Pecker's original
cross-venue dashboard.

| Metric | Backend | Frontend | Important caveat / next step |
| --- | --- | --- | --- |
| One-minute OHLCV | Implemented | Implemented | PDF calls for five-minute display; UI can aggregate to 5m |
| Tape speed | Trade count per candle | Implemented | Define whether spot and perp trades should remain combined |
| Perp/spot imbalance | Cumulative quote-volume delta difference | Implemented | Uses Binance for both legs, not Bybit minus Bitstamp |
| Premium | Perp price divided by spot price | Implemented | Confirm ratio versus spread presentation |
| Open interest | Current OI plus rolling normalization | Implemented | Poll/backfill cadence should be visible in UI health |
| Spot pressure | Implemented in candle model | Not displayed | Validate reset policy and volatility weighting against reference |
| Book balance | Best-bid/best-ask proxy only | Not displayed | PDF requires full depth within 5%; ingest a depth stream before labeling this complete |
| Liquidation delta | Binance forced-order feed | Not displayed | Confirm buy/sell liquidation sign convention with fixtures |
| VWAP and deviation bands | Implemented | Implemented | Current reset logic is Monday 13:30 UTC; clarify daylight-saving policy |
| Order-book visualization | Not implemented | Not implemented | Requires a maintained depth book, throttled snapshots, and persistent-block rules |
| TPO / volume profile | Experimental `quant-lab` feature | Experimental controls | Keep outside the core build until contracts and tests stabilize |
| Screenshot notification | Not implemented | Dashboard is renderable | Add a separate capture/notifier service after the dashboard is deterministic |

## Recommended sequence

1. Make the existing BTC pipeline deterministic: version the WebSocket schema, unify timestamp
   units, and add recorded replay tests for every live event type.
2. Finish the four decision metrics already present in backend state: spot pressure, book balance,
   liquidation delta, and open-interest health.
3. Add full order-book depth only after memory and bandwidth are measured on the target Pi.
4. Add a headless screenshot worker with a stable viewport and explicit readiness signal.
5. Deliver images through a provider adapter (for example, a private bot or push service) with
   credentials supplied only through environment variables.

## Metric acceptance rule

A metric is complete only when it has a documented venue and formula, explicit units and reset
policy, invalid/stale-data behavior, a fixture-backed backend test, and a frontend rendering test
or deterministic screenshot.
