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
- If `total_trades_today == 0`, `latest_trade_time` may be `"unknown"`.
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
The current contract is schema version 2. Every server message includes `schema_version: 2` and a
`type` discriminator. The first message on a connection is:

`{ "schema_version": 2, "type": "protocol", "symbol": "BTCUSDT", "timestamp_unit": "milliseconds" }`

All `time`, `candle_open_time`, and `current_time` fields on the wire are UNIX epoch milliseconds.
Internal candle state may continue to use seconds; conversion happens at the outbound boundary.

Supported message types:
- `historical`: `{ data, count }`, where each row is `TotalData`. Each row includes `provenance`,
  with an independent source for candle, bands, tape speed, perp imbalance, premium, open interest,
  spot pressure, book balance, and liquidation delta. A source of `unavailable` must not be
  displayed as observed data. `price_only` remains for v1 compatibility.
- `candle`: `{ time, open, high, low, close, volume, tape_speed }`
- `oi`: `{ time, value }`
- `premium`: `{ time, value }`
- `spot_pressure`: `{ time, value, volatility_k, mid_price }`
- `book_balance`: `{ time, balance_pct, total_bid_value, total_ask_value, mid_price }`
- `liquidation_delta`: `{ time, cumulative_delta, buy_liquidations, sell_liquidations, last_delta }`
- `tape_speed`: `{ time, value }`
- `imbalance`: `{ time, value, perp_delta, spot_delta }`
- `bands`: `{ time, vwap, outer_upper, outer_lower, inner_upper, inner_lower }`
- `system`: `{ event, status, details?, data? }`

Invariants:
- Normalized `time` aligns to the candle interval for candle/bands/imbalance messages.
- `open <= high`, `low <= high`, and `low <= close <= high` for candles.
- `volume` and `tape_speed` are non-negative.
- `value` fields are raw (not normalized).
- Spot pressure and liquidation values are USDT quote notional; positive is buy-side pressure.
- Spot pressure and liquidation delta are cumulative within the configured weekly dashboard
  session (Monday at `trading.vwap_session_start_utc`, `13:30` by default). Their versioned
  checkpoint is restored only within the same session. After the historical batch, a newly
  connected client receives the latest restored flow snapshots; snapshot `last_delta` is `0`.
- Book balance is `(bid_notional - ask_notional) / (bid_notional + ask_notional) * 100` for all
  maintained spot levels inside the configured percentage band around mid-price.
- A Binance forced order with side `BUY` contributes positive liquidation delta; `SELL` contributes
  negative delta. Notional is filled quantity times average price (falling back to order price).
- Consumers must reject any schema version they do not support. Additive fields within v2 are
  permitted; renames, removals, unit changes, or semantic changes require a new schema version.
- Stored spot trades are not replayed into synchronized futures/spot indicators. Startup pairs
  closed one-minute Binance futures and spot klines for the current weekly session. Tape speed is
  the futures trade count; minute flow is `2 * taker_buy_quote_volume - quote_volume`; perp
  imbalance is cumulative futures flow minus cumulative spot flow; premium is futures close divided
  by spot close. Five-minute OI samples are held forward and marked `open_interest_history`.
- Completed live minute rows are appended locally. On restart they enrich exchange-derived rows at
  field granularity: closed klines remain authoritative for OHLC and flow, while persisted live OI,
  spot pressure, liquidation delta, and depth-based book balance take precedence for those fields.
  Event-only metrics are never reconstructed from klines.
- Active spot-pressure and book-balance feeds are stale after 15 seconds without a live event.
  Liquidation silence is not stale by itself because forced-order events are sparse; consumers use
  connection/source health for that feed.

### Relative ranges channel
Payload schema:
- `schema_version`: `2`
- `type`: `"relative_ranges"`
- `ranges`:
  - `tape_speed`: `{ min, max }`
  - `open_interest`: `{ min, max }`
  - `perp_imbalance`: `{ max }`
  - `premium`: `{ min, max }`

Invariants:
- Range min/max are monotonic across recalculations for a stable dataset.
- `max` values are non-negative; `min` may be negative for premium.

## Buffer invariants (RollingWeeklyData)
- Capacity is fixed; `len()` never exceeds `capacity()`.
- Candles are deduplicated by timestamp on insert.
- Mutations occur only through explicit APIs (no public field access).
- Metrics whose provenance is `unavailable` do not participate in indicator normalization ranges.
