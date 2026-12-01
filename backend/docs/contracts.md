# Backend contracts

## WebSocket

The endpoint is `/ws?symbol=BTCUSDT`. Schema **17** uses millisecond timestamps and requires a
coordinated backend/frontend deployment. The `protocol` handshake identifies the symbol and feature
artifact. Clients then send `subscribe_features` with a supported timeframe and increasing
`subscription_id`. The server returns `feature_snapshot`, `feature_delta`, or `feature_status`.
When the handshake advertises `compact_feature_overlays`, a client can subscribe with
`compact_overlays: true`. A matching delta can then send `overlays_unchanged: true` and omit
the session range field. The client reuses its validated overlays and advances the revision. Full
snapshots always include session ranges.
Profiles (`open_interest_profile`) and maintenance events (`system`) retain their own channel.

Computed bars include OHLCV, OI/funding/trade observations, cross-venue perpetual rolling bands and rolling CVD. Overlay geometry uses indices into exactly that publication's ordered bars. Full
snapshots replace all display state; patches require a matching publisher epoch, artifact and base
revision. Subscription IDs isolate rapid timeframe changes. A missed watch revision causes the server
to send a new full snapshot. There is no raw-minute execution or live-precedence merge in the UI.

See the [feature publication contract](../../docs/research-data-contract.md#server-feature-publication)
for fields, resource limits, freshness, the headless decision endpoint, and replay instructions.

### CVD inputs and frontend background

`trade_delta` is nullable. When present, it contains:

| Field | Meaning |
| --- | --- |
| `perp`, `spot` | Absolute signed quote-notional totals for the current minute, separately for perpetuals and spot; aggressive buys positive, sells negative |
| `perp_volume`, `spot_volume` | Optional total unsigned quote notionals for those same minutes/venues; older rows can omit them |
| `universe_mask` | Active trade legs (3839). Coinbase contributes only its spot leg. |
| `trade_count` | Optional combined spot/perpetual trade count |
| `complete` | Collection-continuity marker; false for startup/gaps and conservatively false for reconstructed archive deltas |

Live updates replace the minute's previous totals; they must not be added repeatedly. The server feature engine
requires finite paired `perp` and `spot` values. Missing pairs produce unavailable background samples;
finite pairs marked incomplete remain usable and retain partial metadata. This is not a new per-venue
coverage gate. Volume denominators and trade counts are not used by the CVD background.

The server feature engine sums minute deltas into the selected timeframe, accumulates each leg, and computes
`D = cumulativePerpDelta - cumulativeSpotDelta`. Each candle uses the mean and population standard
deviation of finite D observations in its trailing 1,440 candle slots, including itself:
`z = (D - meanD) / stdD`. A flat window gives zero. The score is not range-normalized or clipped
at two standard deviations. With `s = max(0, abs(z) - 1)`, opacity is `0.5 * s / (1 + s)`;
positive deviations beyond +1 are red and negative deviations below -1 are cyan. The +/-1 region
is transparent. See [Aggregate CVD](../../docs/indicators.md#aggregate-cvd) for the full display contract.

Weekly CVD counters remain only in schema-8 storage and schema-5 checkpoints; schema 19
never transmits them. Minute deltas are the CVD feature inputs. Missing deltas stay unavailable.
The dedicated `ChartMinute` DTO separates the wire contract from `TotalData` persistence.
Stored candle keys are explicitly seconds (`candle_open_time_secs` internally); observation times
are milliseconds (`current_time_ms`). `UnixSeconds` and `UnixMillis` conversions are explicit,
and chart messages require millisecond values. Numeric magnitude is not used to guess these units.

### Progressive history

Backfill commits canonical minute corrections to the durable journal. The publisher then recomputes
all dependent features in the retained window and compares complete output bars. Each changed bar
is replaced, never added to the preceding value. The watch channel coalesces publications without
queuing an unbounded history per client. Decision replay uses the durable revision cursor and
availability timestamp, not retrospective chart state.

## Units

- time: Unix milliseconds on the wire
- price: quote currency per selected base asset (BTC or ENA)
- candle volume and CVD: quote notional, treating USD, USDC, and USDT at parity
- open interest: selected base asset
- implied funding: decimal rate per eight hours (`0.0001 = 0.01%`), weighted by fresh base-asset open interest at that minute
- CVD z-score: dimensionless, calculated by the server feature engine

## Persistence

- Raw Binance spot and perpetual trades use hourly storage partitions.
- Completed active-indicator rows use `minute_metrics.v8.<session>.jsonl`.
- Earlier aggregate schema versions are retained but excluded: they use different weighting methods or venue sets.
- Stored `derivatives` fields deserialize into `FundingMetrics`; absent fields default to unavailable.
- Existing minute files are not rewritten; storage remains schema 7, with the original timestamp units and keys.
- Corrections append an updated minute; the latest persisted row wins.
- Weekly cumulative state uses `indicator_state.v5.json`.
- Persisted live rows take precedence over remotely reconstructed price rows at the same minute.

## Empty history

A new WebSocket client always receives the protocol message. The backend sends and logs a historical
payload only when at least one row exists.

OI candle samples require fresh OI from all five perpetual venues (mask 47). `ohlc.coverage_complete: true` certifies
that every included sample used that complete venue set; samples during incomplete coverage are
omitted. It does not certify continuous coverage. Minutes without any complete sample are unavailable.
The loader also requires `ohlc.venue_mask` to equal 47, so older totals are rebuilt from five exchange inputs.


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
