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
Messages are JSON with a `type` discriminator.

Timestamp compatibility note: the current unversioned protocol is inconsistent. Historical
`candle_open_time` values and most live event `time` values are UNIX seconds, while `oi.time` is
UNIX milliseconds. Clients must normalize at the protocol boundary (the bundled frontend uses
`toEpochMilliseconds`). A future versioned schema should migrate every wire timestamp to
milliseconds in one atomic contract change.

Supported message types:
- `candle`: `{ time, open, high, low, close, volume, tape_speed }`
- `oi`: `{ time, value }`
- `premium`: `{ time, value }`
- `tape_speed`: `{ time, value }`
- `imbalance`: `{ time, value, perp_delta, spot_delta }`
- `bands`: `{ time, vwap, outer_upper, outer_lower, inner_upper, inner_lower }`
- `system`: `{ event, status, details?, data? }`

Invariants:
- Normalized `time` aligns to the candle interval for candle/bands/imbalance messages.
- `open <= high`, `low <= high`, and `low <= close <= high` for candles.
- `volume` and `tape_speed` are non-negative.
- `value` fields are raw (not normalized).

### Relative ranges channel
Payload schema:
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
