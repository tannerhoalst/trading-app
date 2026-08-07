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
The current contract is schema version 3. Every server message includes `schema_version: 3` and a
`type` discriminator. The first message on a connection is:

`{ "schema_version": 3, "type": "protocol", "symbol": "BTCUSDT", "timestamp_unit": "milliseconds" }`

All `time`, `candle_open_time`, and `current_time` fields on the wire are UNIX epoch milliseconds.
Internal candle state may continue to use seconds; conversion happens at the outbound boundary.

Supported message types:
- `historical`: `{ data, count }`, where each row is `TotalData`. Each row includes `provenance`,
  with an independent source for candle, bands, tape speed, perp imbalance, premium, open interest,
  spot pressure, book balance, and liquidation delta. A source of `unavailable` must not be
  displayed as observed data. `price_only` remains for v1 compatibility.
- `candle`: `{ time, open, high, low, close, volume, tape_speed }`
- `oi`: `{ time, value }`
- `premium`: `{ time, basis_bps, normalized_score, mark_price, index_price }`
- `spot_pressure`: `{ time, value, volatility_k, mid_price }`
- `book_balance`: `{ time, balance_pct, total_bid_value, total_ask_value, mid_price }`
- `liquidation_delta`: `{ time, cumulative_delta, buy_liquidations, sell_liquidations, last_delta }`
- `tape_speed`: `{ time, value }`
- `imbalance`: `{ time, value, perp_delta, spot_delta }`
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
- Consumers must reject any schema version they do not support. Additive fields within v3 are
  permitted; renames, removals, unit changes, or semantic changes require a new schema version.
- Stored spot trades are not replayed into synchronized futures/spot indicators. Startup pairs
  closed one-minute Binance futures and spot klines for the current weekly session. Tape speed is
  the futures trade count; minute flow is

  $$
  \Delta_t = 2Q_t^{\mathrm{taker\ buy}} - Q_t^{\mathrm{total}}
  $$

  perp imbalance is cumulative futures flow minus cumulative spot flow. Five-minute OI samples are
  held forward and marked `open_interest_history`.
- Historical perp premium is the close of Binance's one-minute
  `/fapi/v1/premiumIndexKlines` observation converted to basis points,
  $b_t = C_t \times 10{,}000$, and marked `premium_index_history`. It is not reconstructed from
  ordinary futures and spot candles.
- Live perp premium is the synchronized mark/index basis from Binance's mark-price event:

  $$
  b_t = \left(\frac{P_t^{\mathrm{mark}}}{P_t^{\mathrm{index}}} - 1\right)10{,}000.
  $$

  It is marked `mark_index_live`. The backend accepts the futures stream when available and polls
  `/fapi/v1/premiumIndex` at the configured fallback interval, so a silent optional stream cannot
  freeze the indicator. Positive values mean the perpetual mark trades above the index; negative
  values mean it trades below the index.
  Historical premium-index observations and live mark/index observations share units and direction,
  but retain distinct provenance because their exchange methodologies are not identical.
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
- `schema_version`: `3`
- `type`: `"relative_ranges"`
- `ranges`:
  - `tape_speed`: `{ min, max }`
  - `open_interest`: `{ min, max }`
  - `perp_imbalance`: `{ max }`
  - `premium`: `{ scale_bps }`

Invariants:
- Tape-speed and open-interest min/max describe the active rolling-week dataset and can move when an
  extreme enters or expires from that window.
- Perp premium is zero-centered. `scale_bps` is the configured absolute percentile of available
  weekly basis observations (95th percentile by default), floored by
  `trading.premium_min_scale_bps` ($1\ \mathrm{bp}$ by default). The dashboard score is

  $$
  s_t = \operatorname{clamp}\!\left(\frac{b_t}{S_t}, -1, 1\right).
  $$
- `basis_bps` is the authoritative observation. `normalized_score` and `scale_bps` are presentation
  state which make ordinary positive and negative deviations legible without letting a single
  outlier flatten the rest of the week.

## Buffer invariants (RollingWeeklyData)
- Capacity is fixed; `len()` never exceeds `capacity()`.
- Candles are deduplicated by timestamp on insert.
- Mutations occur only through explicit APIs (no public field access).
- Metrics whose provenance is `unavailable` do not participate in indicator normalization ranges.
