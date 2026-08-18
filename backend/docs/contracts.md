# Backend Data Contracts and Invariants

This document is the formal contract for storage, REST, and WebSocket payloads. It is
intended to be stable and versioned when changes are required.

## StoredTrade (storage + REST)
- `price`: u64, scaled integer (price * 1e2).
- `quantity`: u64, scaled integer (quantity * 1e8).
- `timestamp`: u64, UNIX epoch milliseconds.
- `is_buyer_maker`: bool, maker side flag from the exchange.
- JSONL files are append-only. A given date directory is treated as immutable
  once the day has completed.

## REST contracts

### /api/status
Response schema:
- `status`: string, expected `"running"`.
- `total_trades_today`: number, count of trades in the current UTC date.
- `latest_trade_time`: RFC3339 timestamp string or `"unknown"` when no trades.

Invariants:
- If $\mathtt{total\_trades\_today}=0$, `latest_trade_time` may be `"unknown"`.
- Timestamps are in UTC.

### /api/trades/range
Query params:
- `start`, `end`: `YYYY-MM-DD` (inclusive range, max 31 days).
- `limit`: 1..10000 (default 5000).
- `offset`: >= 0.
- `include_total`: bool (default true).

Response schema:
- `trades`: array of StoredTrade JSON objects.
- `total_available`: number. When `include_total=false`, this may be the count
  collected so far (short-circuit mode).
- `total_complete`: bool. `true` only when a full scan completed.
- `next_offset`: number or null.

Invariants:
- Trade order is append order within each file and date.
- When `include_total=false`, the server may stop scanning once the page is
  filled and set `total_complete=false`.

## WebSocket contracts

### Live channel (/ws)
The current contract is schema version 7. Every server message includes `schema_version: 7` and a
`type` discriminator. The first message on a connection is:

`{ "schema_version": 7, "type": "protocol", "symbol": "BTCUSDT", "timestamp_unit": "milliseconds" }`

All `time`, `candle_open_time`, and `current_time` fields on the wire are UNIX epoch milliseconds.
Internal candle state may continue to use seconds; conversion happens at the outbound boundary.

Supported message types:
- `historical`: `{ data, count }`, where each row is `TotalData`. Each row includes `provenance`,
  with an independent source for candle, bands, tape speed, perp imbalance, premium, open interest,
  spot pressure, book balance, and liquidation delta. A source of `unavailable` must not be
  displayed as observed data. `price_only` remains for v1 compatibility.
- `candle`: `{ time, open, high, low, close, volume, tape_speed }`
- `oi`: `{ time, value }`
- `premium`: `{ time, basis_bps, normalized_score, perp_price, usd_spot_price }`
- `spot_pressure`: `{ time, value, volatility_k, mid_price }`
- `book_balance`: `{ time, balance_pct, total_bid_value, total_ask_value, mid_price }`
- `liquidation_delta`: `{ time, cumulative_delta, buy_liquidations, sell_liquidations, last_delta }`
- `tape_speed`: `{ time, value }`
- `imbalance`: `{ time, value, normalized_score, perp_delta, spot_delta }`, where `value` is the raw
  three-hour opposing-flow state, `normalized_score` is its continuously recomputed signed reversal
  confidence in `[-1, 1]`, and both deltas are current-candle USDT quote notional. Schema v7
  replaced the schema-v6 attack/decay envelope with current-evidence spectrum semantics.
- `bands`: `{ time, vwap, std, outer_upper, outer_lower, inner_upper, inner_lower }`
- `volume_profile`: `{ session_start, observed_from, observed_to, bin_size, value_area_pct,
  total_quote_volume, point_of_control, value_area_low, value_area_high, source, coverage, bins }`.
  Each bin is `{ price, quote_volume, in_value_area }`.
- `system`: `{ event, status, details?, data? }`

Invariants:
- Normalized `time` aligns to the candle interval for candle/bands/imbalance messages.
- $\mathtt{open} \le \mathtt{high}$, $\mathtt{low} \le \mathtt{high}$, and
  $\mathtt{low} \le \mathtt{close} \le \mathtt{high}$ for candles.
- `volume` and `tape_speed` are non-negative.
- `value` fields are raw (not normalized).
- Spot pressure and liquidation values are USDT quote notional; positive is buy-side pressure.
- Spot pressure and liquidation delta are cumulative within the configured weekly dashboard
  session (Monday at `trading.vwap_session_start_utc`, `13:30` by default). Their versioned
  checkpoint is restored only within the same session. After the historical batch, a newly
  connected client receives the latest restored flow snapshots; snapshot `last_delta` is `0`.
- Book balance is

  $$
  B = \frac{N_{\mathrm{bid}} - N_{\mathrm{ask}}}
           {N_{\mathrm{bid}} + N_{\mathrm{ask}}} \times 100
  $$

  for all maintained spot levels inside the configured percentage band around mid-price.
- A Binance forced order with side `BUY` contributes positive liquidation delta; `SELL` contributes
  negative delta. Notional is filled quantity times average price (falling back to order price).
- Consumers must reject any schema version they do not support. Additive fields within v7 are
  permitted; renames, removals, unit changes, or semantic changes require a new schema version.
- Stored spot trades are not replayed into synchronized futures/spot indicators. Startup pairs
  closed one-minute Binance futures and spot klines for the current weekly session. Tape speed is
  the futures trade count; minute flow is

  $$
  \Delta_t = 2Q_t^{\mathrm{taker\ buy}} - Q_t^{\mathrm{total}}
  $$

  Paired minutes are consolidated into five-minute bars. Each venue's signed flow is scaled by its
  own trailing median five-minute activity. The opposition coefficient is zero for same-direction
  pressure and approaches one for balanced opposing pressure. Weighted increments accumulate over
  36 bars (three hours) as raw `perp_imbalance`, which is positioned against a trailing 1,440-bar
  (five-day) 5th/50th/95th-percentile baseline. `relative_perp_imbalance` continuously combines
  aligned extremity (40%), rolling opposition quality (25%), 15-minute reversal quality (25%), and
  rolling activity quality (10%) using a weighted geometric score. At least 288 prior baseline
  samples are required. No display value is carried or decayed between closed flow bars. Five-minute
  OI samples are held forward and marked `open_interest_history`.
- Historical USD premium pairs closed one-minute Binance BTCUSDT perpetual and Bitstamp BTC/USD
  spot candles with identical open timestamps:

  $$
  b_t = \left(\frac{P_t^{\mathrm{Binance\ perp}}}
  {P_t^{\mathrm{Bitstamp\ USD\ spot}}} - 1\right)10{,}000.
  $$

  It is marked `usd_premium_history`. Live values use the latest Binance perpetual trade and
  Bitstamp public ticker, are marked `usd_premium_live`, and are skipped if either venue price is
  older than 30 seconds. Closed-candle and live-last observations retain distinct provenance.
- Completed live minute rows are appended locally. On restart they enrich exchange-derived rows at
  field granularity: closed klines remain authoritative for OHLC and flow, while persisted live OI,
  spot pressure, liquidation delta, and depth-based book balance take precedence for those fields.
  Event-only metrics are never reconstructed from klines.
- Active spot-pressure and book-balance feeds are stale after 15 seconds without a live event.
  Liquidation silence is not stale by itself because forced-order events are sparse; consumers use
  connection/source health for that feed.
- Volume profile is quote-notional volume at price from BTCUSDT USDT-margined perpetual trade
  prints only. It never incorporates spot trades. Fixed-width price bins use
  `trading.volume_profile_bin_size`; the POC is the largest bin and the contiguous value area expands
  from the POC until it reaches `trading.volume_profile_value_area_pct` (70% by default).
- Volume profile resets at the configured weekly dashboard session and is restored from the
  dedicated futures-trade store after restart. Startup aligns its lower bound to the earliest
  historical candle sent to the chart, then fills the missing interval from Binance
  `/fapi/v1/aggTrades`, working backward from the first local print and broadcasting
  progressive snapshots. Aggregate trades preserve executed quantity at price; candle volume is
  never distributed or estimated. `coverage` is `locally_observed`,
  `exchange_backfill_in_progress`, or `exchange_backfilled_and_live`. `observed_from` and
  `observed_to` always bound the actual captured prints. Historical bins are atomically checkpointed
  in `volume_profile.v1.json`; historical REST trades are not redundantly retained as raw JSONL.

### Relative ranges channel
Payload schema:
- `schema_version`: `7`
- `type`: `"relative_ranges"`
- `ranges`:
  - `tape_speed`: `{ min, max }`
  - `open_interest`: `{ min, max }`
  - `perp_imbalance`: `{ max }`
  - `premium`: `{ window_minutes, minimum_samples }`

Invariants:
- Tape-speed and open-interest min/max describe the active rolling-week dataset and can move when an
  extreme enters or expires from that window.
- USD premium is ranked causally inside the configured trailing window. With $n_t$ available
  observations, the tie-aware rank and dashboard score are

  $$
  \begin{aligned}
  r_t &= \frac{N_{<}(b_t) + \tfrac{1}{2}\left(N_{=}(b_t)-1\right)}{n_t-1} \\
  s_t &= 2r_t - 1.
  \end{aligned}
  $$
- The default `window_minutes` is 7,200 (five days). `normalized_score` stays neutral until
  `minimum_samples` observations exist (20 by default). Only observations at or before $t$ enter
  its rank; there is no historical lookahead.
- `basis_bps` is the authoritative observation. `normalized_score` is relative presentation state,
  not a probability or direct trade instruction.

## Buffer invariants (RollingWeeklyData)
- Capacity is fixed; `len()` never exceeds `capacity()`.
- Candles are deduplicated by timestamp on insert.
- Mutations occur only through explicit APIs (no public field access).
- Metrics whose provenance is `unavailable` do not participate in indicator normalization ranges.
