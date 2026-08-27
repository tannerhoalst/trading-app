# Backend contracts

## WebSocket

The endpoint is `/ws`. Every message contains `schema_version: 10`, a `type` discriminator, and
millisecond timestamps.

Messages:

- `protocol`: `{ schema_version, type, symbol, timestamp_unit }`
- `historical`: `{ schema_version, type, count, data }`; omitted when no rows exist
- `candle`: `{ time, open, high, low, close, volume }`
- `oi`: `{ time, value }`
- `cvd`: `{ time, perp_cvd, spot_cvd }`
- `premium`: `{ time, basis_bps, perp_price, spot_price }`
- `bands`: `{ time, vwap, std, outer_upper, outer_lower, inner_upper, inner_lower }`
- `open_interest_profile`: aggregate profile metadata and bins
- `system`: maintenance lifecycle events

Historical minute rows contain `candle`, `bands`, `open_interest`,
`cumulative_perp_volume_delta`, `cumulative_spot_volume_delta`, `premium`, and `provenance`.
Provenance is tracked independently for `candle`, `bands`, `open_interest`, `perp_cvd`, `spot_cvd`,
and `premium`; `unavailable` values must remain blank in clients.

## Units

- time: Unix milliseconds on the wire
- price and premium reference prices: USDT per BTC
- candle volume and CVD: USDT quote notional
- open interest: BTC
- premium: basis points (`100 bps = 1%`)

## Persistence

- Raw Binance spot and perpetual trades use hourly storage partitions.
- Completed active-indicator rows use `minute_metrics.v5.<session>.jsonl`.
- Weekly cumulative state uses `indicator_state.v2.json`.
- Persisted live rows take precedence over remotely reconstructed price rows at the same minute.

## Empty history

A new WebSocket client always receives the protocol message. The backend sends and logs a historical
payload only when at least one row exists.
