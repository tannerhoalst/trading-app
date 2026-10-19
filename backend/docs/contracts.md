# Backend contracts

## WebSocket

The endpoint is `/ws`. Every message contains `schema_version: 14`, a `type` discriminator, and
millisecond timestamps.

Messages:

- `protocol`: `{ schema_version, type, symbol, timestamp_unit }`
- `historical`: `{ schema_version, type, count, data }`; omitted when no rows exist
- `candle`: `{ time, open, high, low, close, volume }`
- `oi`: `{ time, value, ohlc: { open, high, low, close, coverage_complete } }`
- `cvd`: `{ time, perp_cvd, spot_cvd }`
- `derivatives`: `{ time, funding_rate, funding_venues, liquidations, long_liquidations, short_liquidations, liquidation_venues, liquidation_partial }`
- `bands`: `{ time, vwap, std, outer_upper, outer_lower, inner_upper, inner_lower }`
- `open_interest_profile`: aggregate profile metadata and bins
- `system`: maintenance lifecycle events

Historical minute rows contain `candle`, `bands`, `open_interest`, optional `open_interest_ohlc`,
`cumulative_perp_volume_delta`, `cumulative_spot_volume_delta`, `derivatives`, and `provenance`.
Provenance is tracked independently for `candle`, `bands`, `open_interest`, `perp_cvd`, and `spot_cvd`; `unavailable` values must remain blank in clients.

The historical `derivatives` object has the same fields as the live message except `time`.
`funding_rate`, `liquidations`, `long_liquidations`, and `short_liquidations` are nullable; null is unavailable and zero is an observed zero.
Venue masks use bits 0–3 for Binance, Bybit, OKX, and Hyperliquid respectively.
Liquidations use only bits 0–2 (Binance, Bybit, OKX); Hyperliquid is unavailable. `liquidation_partial` flags gaps/startup within a minute; even a
fully observed minute contains only events the public feeds report. Live liquidation values are
absolute minute totals, including late corrections, so clients must replace rather than increment.

## Units

- time: Unix milliseconds on the wire
- price: USDT per BTC
- candle volume and CVD: USDT quote notional
- open interest: BTC
- implied funding: decimal rate per eight hours (`0.0001 = 0.01%`), weighted by fresh BTC open interest at that minute
- liquidations: total reported USD/USDT quote notional per minute (USD and USDT at parity)

## Persistence

- Raw Binance spot and perpetual trades use hourly storage partitions.
- Completed active-indicator rows use `minute_metrics.v7.<session>.jsonl`.
- Earlier aggregate schema versions are retained but excluded: they use different weighting methods or venue sets.
- Missing `derivatives` fields default to unavailable.
- Late liquidation corrections append an updated minute; the latest persisted row wins.
- Weekly cumulative state uses `indicator_state.v4.json`.
- Persisted live rows take precedence over remotely reconstructed price rows at the same minute.

## Empty history

A new WebSocket client always receives the protocol message. The backend sends and logs a historical
payload only when at least one row exists.

`long_liquidations` and `short_liquidations` are independent nonnegative USD/USDT minute totals.
For new observed minutes, their sum equals `liquidations`. Older rows without direction keep null
side totals. Clients plot shorts upward and longs downward; the negative plotting coordinate is
not a negative stored amount. Multi-minute candles sum each side independently.

Legacy premium fields in saved rows are ignored and are no longer calculated or published.

OI candle samples require fresh OI from all four venues. `ohlc.coverage_complete: true` certifies
that every included sample used that complete venue set; samples during incomplete coverage are
omitted. It does not certify continuous coverage. Minutes without any complete sample are unavailable.
Legacy OI without this marker is hidden on load without rewriting the saved files.


### Market selection

`/ws?symbol=BTCUSDT` and `/ws?symbol=ENAUSDT` select an isolated market snapshot and live channel.
Omitting the query selects `binance.symbol`; unsupported or disabled symbols return HTTP 400.
The initial protocol message includes `symbol`, `base_asset`, `price_decimals`, and `available_symbols`. Candle and
indicator payloads retain schema v14 and belong to that connection's market. Open-interest profile
`source` is `aggregate_base_open_interest_and_oi_weighted_perp_price`; OI quantities are in the
selected base asset. Consumers must discard the previous market's state when switching.
