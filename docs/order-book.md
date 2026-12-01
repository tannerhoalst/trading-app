# Order-book imbalance and order-flow imbalance

The first release collects **Binance BTCUSDT USDⓈ-M perpetual L2 only**. It provides a durable recorder, Rust order-book reconstruction, historical imports, a read-only API, and two optional chart panes. It does not place orders or establish a profitable trading signal.

## Running and viewing

Restart the backend and frontend with `./scripts/dev.sh` after stopping the existing launcher normally. The existing process is not hot-patched. Default service collection records the BTC book independently of open browsers. `[orderbook].enabled = false` disables it. `collection.instruments` still controls service subscriptions; explicitly selecting `on_demand` mode also makes this recorder chart-dependent.

Open **Chart settings → Order book / order flow**. Select Best quote / 1 bp / 5 bp / 10 bp for OBI and raw / depth-normalized OFI. These are additional panes; tape speed remains available. Hover a book pane for venue, aggregation, coverage and feed status. Empty intervals are gaps. The price chart's existing timeframe and viewport control both panes.

The default stream is `btcusdt@depth@0ms`, with a REST snapshot of at most 1,000 levels per side. “0ms” is Binance's stream name, **not** a promise of tick-by-tick or zero-latency delivery. Capture manifests record the configured endpoints. A separate 100ms stream was also smoke-tested, but is not the default.

The implementation is in `backend/src/orderbook`. It does not send raw book updates to browsers or run a financial feature engine in the frontend.

## Feature contract, version 1

Every native depth message is applied atomically, including both sides. Prices and base-asset quantities use checked integers at a scale of 10^8; map keys and depth-band boundaries are integer arithmetic. Unsupported precision and malformed values fail validation. Features are emitted as floating-point numbers, with the engine source SHA-256 alongside the schema version.

| Output | Definition |
| --- | --- |
| Best-quote OBI | `100 × (bid quantity − ask quantity) / (bid quantity + ask quantity)` |
| 1/5/10 bp OBI | Same ratio using all known levels within that distance of the midpoint, separately for each band |
| Atomic OFI | Price-aware Cont–Kukanov–Stoikov best-quote contribution, in BTC |
| Trailing OFI | Sum of atomic contributions in `(as_of − window, as_of]`, for 1, 5 and 30 seconds |
| Normalized trailing OFI | Window OFI divided by time-weighted mean `(best bid quantity + best ask quantity) / 2` |
| Chart OBI | Time-weighted mean within the displayed candle |
| Chart OFI | Sum of atomic contributions within the displayed candle; never the sum of overlapping trailing windows |
| Normalized chart OFI | Candle OFI divided by its time-weighted mean best-quote depth |
| Context | Spread, bid/ask depth, sequence identity, source freshness, window availability, per-band coverage, resets and source dataset IDs |

The atomic contribution is

```
e = 1(bid >= old_bid) * bid_qty - 1(bid <= old_bid) * old_bid_qty
  - 1(ask <= old_ask) * ask_qty + 1(ask >= old_ask) * old_ask_qty
```

OBI is bounded by ±100. OFI and normalized OFI are not probabilities and are not bounded by ±100. No exponential distance weighting or fitted impact coefficient is introduced. Separate depth bands let later research test those choices explicitly.

Initialization, resynchronization, duplicate snapshots and the first sequence bridge do not create artificial flow. An exact duplicate checkpoint snapshot preserves continuity. Other snapshots reset the flow baseline. A closed candle needs all expected milliseconds of coverage and no reset to report complete flow. Incomplete closed intervals have null flow; unavailable depth bands have null OBI. The forming candle may display observed partial values and is marked provisional.

A snapshot only certifies the price interval it covers. Updates outside that interval do not extend the completeness claim. Unknown deeper levels are never treated as empty liquidity. Crossed/empty/exhausted books and broken update chains invalidate the book and trigger a new snapshot.

## Collection and crash recovery

The receiver starts before the REST request and buffers a bounded number of messages. It uses Binance's `U/u/pu` rules to bridge the snapshot and validate subsequent messages. Duplicate or older deliveries cannot refresh source freshness. Each replacement socket has a new timeout state. A five-second input timeout, sequence discontinuity, overflow or reconstruction failure starts resynchronization with bounded reconnect backoff.

A separate bounded writer batches for up to 250 ms or 256 messages. It compresses atomic events into append-only hourly gzip segments and writes checksummed receipt records. Inputs include exchange/event/transaction time, original local receive nanoseconds, sequence IDs, exact normalized levels and gap events. Bootstrap events retain their original receive time; a separate `usable_after_ns` records the snapshot dependency.

Receipt availability is sampled **after** the event segment and directory have been synchronized. Receipt persistence completes before the reconstructed state is published. The publication includes:

- `receipt`: exact segment, offset, length, content hash, capture manifest ID, input cutoff, engine artifact and durable availability.
- `published_at_ms`: publication of that durable book state.
- `feature_as_of_ms`: evaluation time of the trailing windows.
- `served_at_ms`: response construction time. Network delivery and actual strategy decision time must be recorded by the decision consumer; they are not assumed equal to this timestamp.

`GET /api/markets/BTCUSDT/orderbook?decision=true` returns 503 until the source and durable publication are no more than two seconds old, the book is synchronized, and all three trailing windows have warmed up with continuous coverage. It is independent of the older minute-feature eligibility check. Bands can still be null when depth is insufficient: consumers must require the particular bands their model uses.

`GET /api/markets/BTCUSDT/orderbook?timeframe=1m` returns display rollups and the same feature contract. Allowed timeframes are 1m/5m/15m/30m/1h/4h/1d. The default display request is bounded to 2,000 time buckets and retained minute state is bounded to 14 days. `from` permits an earlier range within that retention. The WebSocket subscription's optional `orderbook: true` publishes one compact book message per second, followed by patches since the previous input cursor. The UI updates a separate book-row map, without replacing the price series. Slow clients share the existing socket send deadline and connection limit. The UI marks book publications stalled after three seconds.

Checkpoints preserve the book, rolling windows, minute summaries, provenance and last receipt under a checksum. Startup audits segment boundaries and replays only the journal tail beyond the checkpoint. A new connection must resynchronize even after successful restoration. Torn unacknowledged tails are truncated; committed frame corruption is an error. Recorder failures propagate through service supervision.

## Importing historical depth

Trades, candles, Binance `bookDepth` summaries, and trade-only archives cannot reconstruct this book. The implemented historical adapter is **CryptoHFTData Binance futures order-book Parquet**, with snapshots and incremental updates. It groups consecutive price-level rows by the original message identity, preserves file order and native sequences, and carries state across files. Hourly files are not independent OFI baselines.

```bash
python3 scripts/orderbook_download.py /path/to/book-downloads \
  2026-11-08T12 2026-11-08T13
cargo build --release -p backend
target/release/backend orderbook import trade_data/orderbook \
  /path/to/book-downloads/2026-11-08T12-BTCUSDT.parquet \
  /path/to/book-downloads/2026-11-08T13-BTCUSDT.parquet
```

Supply files in capture order. Imports run outside the live collector, retain original bytes under SHA-256 identities, and select a new immutable dataset manifest. The next collector startup loads its chart summaries. More complete imported rows can replace less complete display rows without modifying the live event journal. Reimporting the same ordered content and engine is idempotent. Provider corrections create another identity; the previous dataset and raw bytes remain available.

Imports and provider correction checks are explicit, not an automatic bulk downloader or paid-data subscription. Downloader failures stop with an error; no missing hour is filled from another venue. Downloads are capped at 512 MiB per hour for qualification. Some older provider files have an outer zstd wrapper or a different schema; the downloader/adapter reject those rather than guessing. Those require an explicitly validated decoder migration.

## Limits

The feed contains aggregated L2 price levels. It cannot distinguish every cancellation from an execution or reveal hidden liquidity. The order book covers Binance BTC perpetuals. Cross-exchange indicators in the other panels use their own venue sets.

## References
 [Cont, Kukanov and Stoikov](https://arxiv.org/abs/1011.6402), [Binance reconstruction rules](https://developers.binance.com/en/docs/products/derivatives-trading-usds-futures/websocket-market-streams/How-to-manage-a-local-order-book-correctly), [Binance derivatives changelog](https://developers.binance.com/en/docs/products/derivatives-trading-usds-futures/change-log), [provider wire format](https://www.cryptohftdata.com/docs/wire-format-binance-futures), [provider corrections](https://www.cryptohftdata.com/docs/data-gaps-and-corrections).
