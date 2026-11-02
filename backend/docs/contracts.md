# Backend contracts

## WebSocket

The endpoint is `/ws`. Every message contains `schema_version: 15`, a `type` discriminator, and
millisecond timestamps.

Messages:

- `protocol`: `{ schema_version, type, symbol, base_asset, price_decimals, available_symbols, timestamp_unit }`
- `historical`: `{ schema_version, type, count, data }`; omitted when no rows exist
- `candle`: `{ time, open, high, low, close, volume }`
- `oi`: `{ time, value, ohlc: { open, high, low, close, coverage_complete } }`
- `cvd`: `{ time, trade_delta }`
- `funding`: `{ time, funding_rate, funding_venues }`
- `open_interest_profile`: aggregate profile metadata and bins
- `system`: maintenance lifecycle events

Historical minute rows contain `candle_open_time`, `current_time`, `candle`, `open_interest`,
optional `open_interest_ohlc` and `trade_delta`, `funding`, and `provenance`.
Provenance is tracked independently for `candle`, `open_interest`, `perp_cvd`, and `spot_cvd`;
`unavailable` values must remain blank in clients. There is no active `bands` message; rolling
bands and anchored VWAPs are calculated from candle OHLCV in the frontend.

The historical `funding` object has the same metric fields as the live message, without
`time`, `type`, or `schema_version`.
`funding_rate` is nullable: null is unavailable and zero is an observed zero.
Venue masks use bits 0–3 for Binance, Bybit, OKX, and Hyperliquid respectively.
Premium and liquidation fields in older saved rows are ignored and are no longer transmitted.

### CVD inputs and frontend background

`trade_delta` is nullable. When present, it contains:

| Field | Meaning |
| --- | --- |
| `perp`, `spot` | Absolute signed quote-notional totals for the current minute, separately for perpetuals and spot; aggressive buys positive, sells negative |
| `perp_volume`, `spot_volume` | Optional total unsigned quote notionals for those same minutes/venues; older rows can omit them |
| `trade_count` | Optional combined spot/perpetual trade count |
| `complete` | Collection-continuity marker; false for startup/gaps and conservatively false for reconstructed archive deltas |

Live updates replace the minute's previous totals; they must not be added repeatedly. The frontend
requires finite paired `perp` and `spot` values. Missing pairs produce unavailable background samples;
finite pairs marked incomplete remain usable and retain partial metadata. This is not a new per-venue
coverage gate. Volume denominators and trade counts are not used by the CVD background.

The frontend sums minute deltas into the selected timeframe, accumulates each leg, and computes
`D = cumulativePerpDelta - cumulativeSpotDelta`. Each candle uses the mean and population standard
deviation of finite D observations in its trailing 1,440 candle slots, including itself:
`z = (D - meanD) / stdD`. A flat window gives zero. The score is not range-normalized or clipped
at two standard deviations. With `s = max(0, abs(z) - 1)`, opacity is `0.5 * s / (1 + s)`;
positive deviations beyond +1 are red and negative deviations below -1 are cyan. The +/-1 region
is transparent. See [Aggregate CVD](../../docs/indicators.md#aggregate-cvd) for the full display contract.

Weekly CVD counters remain only in schema-7 storage and schema-4 checkpoints; schema 15
never transmits them. Minute deltas are the sole CVD chart input. Missing deltas stay unavailable.
The dedicated `ChartMinute` DTO separates the wire contract from `TotalData` persistence.
Stored candle keys are explicitly seconds (`candle_open_time_secs` internally); observation times
are milliseconds (`current_time_ms`). `UnixSeconds` and `UnixMillis` conversions are explicit,
and chart messages require millisecond values. Numeric magnitude is not used to guess these units.

### Progressive history

The initial connection receives a full retained snapshot. Subsequent `historical` messages are
minute-keyed upserts containing only changed rows; `count` is the number of rows in that message,
not the total retained size. Clients merge them and preserve current-connection live overrides.
Backfill batches at completed-hour boundaries after at least 30 seconds and flushes the final batch.
It seeds reconstruction with eleven minutes of preceding context and revisits eleven minutes after
the changed hours. Changes to inferred funding intervals trigger a full reconstruction. Initial
cache scans also reconstruct the full range. The historical OI profile retains unaffected moments.
A client that loses even one broadcast reconnects to obtain a fresh full snapshot; deltas are not a
durable event log. The former `server.ws_lag_disconnect_threshold` setting is retired and ignored
in old configuration files.

## Units

- time: Unix milliseconds on the wire
- price: quote currency per selected base asset (BTC or ENA)
- candle volume and CVD: quote notional, treating USD, USDC, and USDT at parity
- open interest: selected base asset
- implied funding: decimal rate per eight hours (`0.0001 = 0.01%`), weighted by fresh base-asset open interest at that minute
- CVD z-score: dimensionless, calculated only in the frontend

## Persistence

- Raw Binance spot and perpetual trades use hourly storage partitions.
- Completed active-indicator rows use `minute_metrics.v7.<session>.jsonl`.
- Earlier aggregate schema versions are retained but excluded: they use different weighting methods or venue sets.
- Stored `derivatives` fields deserialize into `FundingMetrics`; absent fields default to unavailable.
- Existing minute files are not rewritten; storage remains schema 7, with the original timestamp units and keys.
- Corrections append an updated minute; the latest persisted row wins.
- Weekly cumulative state uses `indicator_state.v4.json`.
- Persisted live rows take precedence over remotely reconstructed price rows at the same minute.

## Empty history

A new WebSocket client always receives the protocol message. The backend sends and logs a historical
payload only when at least one row exists.

OI candle samples require fresh OI from all four venues. `ohlc.coverage_complete: true` certifies
that every included sample used that complete venue set; samples during incomplete coverage are
omitted. It does not certify continuous coverage. Minutes without any complete sample are unavailable.
Legacy OI without this marker is hidden on load without rewriting the saved files.


### Market selection

`/ws?symbol=BTCUSDT` and `/ws?symbol=ENAUSDT` select an isolated market snapshot and live channel.
Omitting the query selects `binance.symbol`; unsupported or disabled symbols return HTTP 400.
The initial protocol message includes `symbol`, `base_asset`, `price_decimals`, and `available_symbols`. Candle and
indicator payloads retain schema v15 and belong to that connection's market. Open-interest profile
`source` is `aggregate_base_open_interest_and_oi_weighted_perp_price`; OI quantities are in the
selected base asset. Consumers must discard the previous market's state when switching.

## Daily raw-trade reconciliation completion

`daily_backfill` with `status="completed"` is sent only after the storage writer acknowledges the
reconciled UTC day. Its `inserted` count reports newly persisted rows; an already reconciled day
reports zero. The in-memory day marker advances at this same acknowledgement boundary. A write
error or missing acknowledgement emits `status="failed"` and leaves that marker unchanged.

Downloads can be cancelled on chart switch or shutdown. Once admitted, the persistence job drains
under the supervisor's writer policy; a timeout reports incomplete shutdown rather than aborting
the write. Writes preserve existing rows and atomically replace each changed hourly JSONL file after
file sync, with directory sync on Unix. A multi-hour day is not one filesystem transaction: earlier
hours may survive a later failure. Retries compare against the current files using the existing
`(timestamp, price, quantity, side)` trade key and add only missing rows. Newly recovered records are
stored by their exchange UTC date/hour; old receipt-hour files remain readable. No chart snapshot
is emitted for these raw-storage-only updates.
