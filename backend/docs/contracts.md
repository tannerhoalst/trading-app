# Backend contracts

## WebSocket

The endpoint is `/ws`. Every message contains `schema_version: 14`, a `type` discriminator, and
millisecond timestamps.

Messages:

- `protocol`: `{ schema_version, type, symbol, base_asset, price_decimals, available_symbols, timestamp_unit }`
- `historical`: `{ schema_version, type, count, data }`; omitted when no rows exist
- `candle`: `{ time, open, high, low, close, volume }`
- `oi`: `{ time, value, ohlc: { open, high, low, close, coverage_complete } }`
- `cvd`: `{ time, trade_delta, perp_cvd, spot_cvd }`
- `derivatives`: `{ time, premium_index, premium_samples, premium_venues, premium_components, premium_coverage_changed, funding_rate, funding_venues, liquidations, long_liquidations, short_liquidations, liquidation_venues, liquidation_partial }`
- `open_interest_profile`: aggregate profile metadata and bins
- `system`: maintenance lifecycle events

Historical minute rows contain `candle_open_time`, `current_time`, `candle`, `open_interest`,
optional `open_interest_ohlc` and `trade_delta`, `cumulative_perp_volume_delta`,
`cumulative_spot_volume_delta`, `derivatives`, and `provenance`.
Provenance is tracked independently for `candle`, `open_interest`, `perp_cvd`, and `spot_cvd`;
`unavailable` values must remain blank in clients. There is no active `bands` message; rolling
bands and anchored VWAPs are calculated from candle OHLCV in the frontend.

The historical `derivatives` object has the same metric fields as the live message, without
`time`, `type`, or `schema_version`.
`premium_index`, `funding_rate`, `liquidations`, `long_liquidations`, and `short_liquidations` are nullable; null is unavailable and zero is an observed zero.
Venue masks use bits 0–3 for Binance, Bybit, OKX, and Hyperliquid respectively.
Liquidations use only bits 0–2 (Binance, Bybit, OKX); Hyperliquid is unavailable. `liquidation_partial` flags gaps/startup within a minute; even a
fully observed minute contains only events the public feeds report. Live liquidation values are
absolute minute totals, including late corrections, so clients must replace rather than increment.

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

`perp_cvd` / `spot_cvd` and historical `cumulative_*_volume_delta` fields are legacy weekly counters.
The background does not derive minute deltas from these counters. Older rows without `trade_delta`
remain unavailable. Z-scores and colors are computed locally; no protocol or persistence schema
change is needed for this display rule.

### Premium samples

`premium_index` is the average of valid OI-weighted mark/index observations in the minute, and
`premium_samples` counts valid five-second slots (up to 12). Larger candles weight minute averages
by sample count. A zero sample count marks unavailable or legacy closing-only data, which the
frontend does not treat as a valid average. `premium_venues` is a contributor bitmask;
`premium_components` holds the last valid observation's inputs in Binance/Bybit/OKX/Hyperliquid
order, not averaged inputs. `premium_coverage_changed` breaks chart continuity. Funding remains
a separate closing estimate. See [Premium Index](../../docs/indicators.md#aggregate-premium-index-oi-weighted).

## Units

- time: Unix milliseconds on the wire
- price: quote currency per selected base asset (BTC or ENA)
- candle volume and CVD: quote notional, treating USD, USDC, and USDT at parity
- open interest: selected base asset
- implied funding: decimal rate per eight hours (`0.0001 = 0.01%`), weighted by fresh base-asset open interest at that minute
- premium: dimensionless mark/index price ratio minus one; displayed as percent
- CVD z-score: dimensionless, calculated only in the frontend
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
side totals. These are retained data fields, not an active chart pane. Multi-minute aggregates
sum each side independently.

Legacy closing-only premium values without a positive sample count are hidden; current sampled
premium averages are calculated and published independently of funding.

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
