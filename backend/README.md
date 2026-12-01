# Backend

Rust service for the Bitcoin Market Observatory. It owns public connectivity to Binance, Bybit,
OKX, Hyperliquid, Coinbase, and Kraken, plus normalization, aggregation, persistence, historical
enrichment, health reporting, and the versioned WebSocket contract consumed by the dashboard.

## Responsibilities

- Aggregate each market’s taker flow across six spot and five perpetual feeds. Normalize perpetual open interest to the base asset and retain Binance price-candle inputs.
- Weight perpetual prices and funding by fresh base-asset open interest;
  keep CVD and total OI as sums. Rolling deviation bands use candle OHLCV in the supervised server feature worker.
- Build canonical one-minute candles and the Pecker-derived decision metrics.
- Bootstrap paired spot/perpetual kline history and five-minute open-interest history.
- Persist raw events, completed live metric rows, and cumulative metric checkpoints.
- Serve bounded REST queries, health and Prometheus endpoints, and WebSocket schema v19.

The backend supplies aligned `trade_delta` minute totals. Weekly cumulative counters remain in
storage/checkpoints only; the chart uses a dedicated DTO without legacy fields.
The server feature worker publishes a 1,440-candle population z-score of verified closing OI for
Open Interest and of cumulative perp-minus-spot CVD for Tape Speed. The chart maps the scores
to background colors with a transparent +/-1 region. See the
[canonical CVD definition](../docs/indicators.md#aggregate-cvd) and
[wire contract](docs/contracts.md#cvd-inputs-and-frontend-background).

The service is read-only with respect to the exchange. It has no order-placement path.

## Run locally

From the repository root:

```bash
./scripts/dev.sh
```

This starts the backend and dashboard together. To run only the backend, use
`cargo run --release --locked -p backend`.

BTCUSDT and ENAUSDT (Ethena) have separate snapshots, live channels, and persistent data.
Service subscriptions initialize at startup and collect without a browser. The default is BTCUSDT;
`--collect BTCUSDT,ENAUSDT` enables both. Chart selection does not affect service collection. BTC uses the existing storage root; ENA uses its `markets/ENAUSDT/` subdirectory.
The selector connects to `/ws?symbol=ENAUSDT` or `/ws?symbol=BTCUSDT`. Historical inputs and
indicator formulas are identical, with asset-specific symbols, contract sizes and price precision.

The default configuration is [config.toml](config.toml). Use `CONFIG_PATH` to select another
configuration and `TRADING_DATA_DIR` to override its storage directory.

```bash
CONFIG_PATH=backend/config.example.toml TRADING_DATA_DIR=/tmp/market-data \
  cargo run -p backend
```

## Backend resource and recovery messages

`performance.memory_limit_mb` is a soft RSS alert threshold for the whole backend process,
not a per-market allocation or a hard memory cap. Desktop defaults use 8192 MiB (8 GiB) for the
combined BTC and ENA process. This reserves no RAM and does not make calculations faster by itself.
One process monitor reports threshold crossings and retains chart history. Persistent growth after
backfill completes still warrants inspection.

Desktop ingestion/live-update channels and each raw-trade writer queue hold up to 8192 entries.
Raw trades flush when a batch reaches 8192; periodic flush checks run every five seconds, and graceful
shutdown also drains the writer. These bounded queues provide burst headroom, not extra chart retention or a
guarantee of higher sustained throughput. The existing release profile enables optimization and LTO,
and Tokio sizes its worker pool from the available CPUs unless `TOKIO_WORKER_THREADS` is overridden.
No fixed Raspberry Pi CPU count is imposed. Service mode starts live collection and historical
recovery for `collection.instruments` (BTCUSDT by default) without a chart connection. Provider
limits and the shared history slot still apply. Unsubscribed display markets load saved state on
first view without opening exchange feeds. HTTP inspection does not initialize them.

Set `collection.mode = "on_demand"` or pass `--collection-mode on_demand` only when chart-driven
collection is desired. That mode retains the prior selection, cancellation, and idle behavior.

The optional `deploy/raspberry-pi/config.toml` keeps its separate compact settings. Explicit values
in existing custom configurations continue to take precedence over generated desktop defaults.

Spot and futures persistence wait asynchronously for space in the bounded disk-writer queue.
Historical bursts therefore slow ingestion while the writer catches up instead of discarding
trades after a short timeout. Real disk-write errors remain visible in logs and storage health.

Spot gap detection uses the trade ID in [Binance's raw trade stream](https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams#trade-streams).
A quiet interval with consecutive IDs does not trigger recovery. Missing IDs, startup recovery,
and reconnections fetch historical trades only for subscribed markets (the selected chart in on-demand mode), including gaps shorter than a second. These
recovery jobs restore raw history; authoritative indicator backfill remains separate. Market
symbols in recovery logs identify which coin is loading. Successful backfill `INFO` messages
are normal progress reports. Subscription admission is checked before every recovery request/retry and
legacy open-interest history page. In on-demand mode, an in-flight request may finish after switching
charts; unselected recovery skips new requests without blocking live connections.
Connection-manager recovery owns a scoped lock: cancellation releases it, and only a successful
paginated range fetch records coverage. Failed or oversized gaps remain uncovered; later completed
intervals do not hide earlier gaps. Short gaps use the same pagination as long gaps.
Daily reconciliation owns its completion-marker lock through download and persistence. Downloads
are cancellable; after handoff, the finite write job drains under the supervisor's writer deadline.
The disk writer compares the downloaded day against current files, merges new rows into their
original UTC date/hour, syncs temporary files, atomically replaces changed hours, and syncs directories
on Unix. This explicit confirmation uses file sync even when live `fsync_on_flush` is disabled.
Only a successful writer acknowledgement advances the day marker and emits `daily_backfill/completed`
and `recovery.persisted`. Failed or lost acknowledgements leave the day eligible for retry. A retry
rechecks already committed hours to avoid inserting the same recovered rows again. Cached file maps
are invalidated after replacement, including when only part of a day was committed before an error.
Raw-trade reconciliation goes directly to storage and does not rebuild or broadcast chart history;
authoritative indicator backfill remains separate.
Binance reconnect backoff resets only after a sufficiently long connected interval; failed connection
attempts and disconnected time do not count as stable uptime.

## Logs

The default compact format uses one line per event and UTC timestamps with millisecond precision.
Feed lifecycle logs include `event`, `symbol`, `venue`, `market`, and `feed`. Binance and Bybit use
`spot` or `perpetual`; OKX/Hyperliquid multiplexed streams use `spot_perpetual`. A socket connection
(`feed.connected`) is distinct from a confirmed subscription (`feed.subscribed`).

`INFO` reports startup, connections, selected-chart changes, and backfill pass summaries. `WARN`
reports recoverable failures, with retry delay where available. `ERROR` is reserved for failures
that need attention, such as storage or worker failures. Routine setup, heartbeats, metadata,
and hourly backfill progress use `DEBUG`. Chart history uses `history.*` events; raw-trade
recovery uses `recovery.*` events so the two jobs cannot be confused.

Set `monitoring.log_level = "debug"` (or `RUST_LOG=backend=debug`) for detailed diagnostics.
Set `monitoring.log_format = "json"` for structured ingestion into a log viewer; JSON output and
redirected terminal logs contain no ANSI color codes. `market.selected`, `collection.started`, and
`collection.stopped` explain selection and live-session transitions. Idle feeds are explicitly marked
paused in health details in on-demand mode; service subscriptions continue across chart changes.
Existing disk data is retained in both modes.

## Verify

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
```

Some connection-manager tests bind loopback ports and therefore require an environment that
permits local sockets.

## Interfaces

| Address | Purpose |
| --- | --- |
| `127.0.0.1:3000` | REST API and health endpoints |
| `127.0.0.1:3001/ws` | Historical snapshot followed by live market events |
| `127.0.0.1:9090/metrics` | Prometheus exposition |

The authoritative payload shapes and invariants are documented in
[docs/contracts.md](docs/contracts.md). Metric instrumentation and known observability gaps are in
[docs/metrics_audit.md](docs/metrics_audit.md).

## Runtime state

All runtime files live below `storage.data_dir` and are ignored by Git:

- Hourly JSONL trade partitions
- `futures_trades/`, a separate BTCUSDT perpetual-print store used for reconciliation
- `indicator_state.v6.json`, the aggregate CVD checkpoint
- `minute_metrics.v8.<session>.jsonl`, append-only completed live indicator rows

Historical rows carry field-level provenance. Exchange history remains authoritative for closed
OHLCV; locally persisted live rows enrich aggregate indicator fields after
restart. Missing history is represented as unavailable, never as fabricated zeroes.

### Indicator backfill

Indicator trade backfill reuses cached hours, then prefers Bybit/OKX official daily archives with
CryptoHFTData as the hourly fallback. Binance retains its direct minute-klines and OI APIs;
Hyperliquid trades and the existing higher-frequency OI/funding observations retain their current
archive sources. Daily downloads are bounded and decoded off the async runtime; only validated
days contribute summaries. Cache schema 6 records provider, validation time, content fingerprint, revision, and reconciliation
state. Compatible older caches remain readable and enter periodic revalidation.
See [historical availability](../docs/indicators.md#historical-availability) for precedence and limits.

To repair the perpetual inputs for every configured market, run this from the repository root.

```bash
cargo run --release --locked -p backend -- repair-perp-history
```

The optional argument limits recovery to a number of recently closed hours. The default covers the retained price window. The command reuses compatible inputs, prunes expired or retired hourly summaries, and reports missing venue-minutes. Successful repairs persist even if another exchange has a gap. Append `--local-journal` to check remaining Hyperliquid gaps against committed local executions, including recordings from before the six-venue upgrade. This pass validates journal integrity and verifies replacements against exchange counts.

Kraken BTC recovery compares hourly trade archives with the exchange’s minute trade counts and falls back to paginated executions. Hyperliquid recovery checks captured fills against exchange candle counts and includes late trades from the next receipt file where needed. Unresolved count differences leave gaps in the affected candles and mark rolling windows that include them partial.

The backfill worker reconstructs OI and OI-weighted funding from Binance, Bybit, OKX, Hyperliquid and Kraken using their five perpetual feeds. Coinbase contributes USD spot trades to CVD and tape speed. Exchange cache IDs are stable across this change. Previous mixed totals are rebuilt from per-exchange inputs.

The opt-in overlap test downloads four official daily files and compares one hour of Bybit/OKX
spot/perpetual trade counts, quote volumes, and signed deltas against CryptoHFTData:

```bash
BACKFILL_SMOKE_SYMBOL=BTCUSDT BACKFILL_SMOKE_HOUR_MS=1793534400000 \
  cargo test -p backend live_official_overlap --locked -- --ignored --nocapture
```

Repeat with `ENAUSDT`; omit the hour to use 12:00 UTC three days ago. On 2026-11-08, both symbols
passed for 2026-11-01 12:00–13:00 UTC: all eight feed comparisons matched total trade counts and
quote volumes, with no minute exceeding the test's 1% volume/delta/count tolerance. This is an
overlap check, not proof that every historical day is complete. Normal tests use local fixtures
and HTTP servers, covering schema/units/time boundaries, corruption, duplicates, provider
precedence, fallback, cache compatibility, and chart-selection admission.

The live open-interest profile groups changes in aggregate base-asset open interest by the contemporaneous
OI-weighted perpetual price. Only venues with both fresh OI and a fresh perpetual price contribute
to profile deltas. A coverage-set change rebases the comparison level, preventing a disconnected
venue from appearing as market OI closure. It does not infer OI distribution from candle volume.

Public-feed connection, heartbeat, subscription-message, and REST throttles are venue-specific.
The audited limits and the conservative policies applied by the backend are documented in
[`../docs/exchange-rate-limits.md`](../docs/exchange-rate-limits.md).

## Configuration policy

`config.toml` is authoritative for exchange URLs, symbol, reconnect behavior, storage, server
binding, metric formulas, and lifecycle boundaries. Environment variables are deployment
overrides, not a second configuration source. Keep `config.example.toml` synchronized whenever a
configuration field is introduced or renamed.

The project is PC-first. VPN connectivity is managed by the host and remains outside the backend
process lifecycle.

## State ownership, history updates, and shutdown

`MarketState` holds retained chart/storage resources, `CollectionSession` holds fresh connection
state and task ownership, and `MarketPublisher` supplies the broadcast capability. Persistence
accepts only `MarketState`; live publishing accepts only `MarketPublisher`. `MinuteHistory` is
the bounded minute buffer and `FundingMetrics` describes the remaining funding observations.
The wire uses schema 19 and explicit `UnixMillis`; stored candle keys remain seconds. Backend and
frontend must be rebuilt together. Existing schema-7 minutes and schema-4 checkpoints are reusable.

The API circuit breaker uses explicit closed/open/half-open phases. Each request owns an admission
permit tied to the phase generation that admitted it. Cancellation and chart deselection release
half-open probe capacity without counting as exchange failures. Completions from an older generation
still contribute request metrics but cannot change the current phase or release another probe's slot.
Transitions log `event="circuit.transition"` with the circuit name and previous/next phase.

Backfill reconstruction runs on the blocking pool, batches changes for at least 30 seconds between
request-boundary refreshes, and commits changed canonical minutes to the research journal. It reconstructs the affected range
with eleven-minute carry context; changed inferred funding intervals fall back to a full rebuild.
The feature worker receives committed rows, recomputes dependent outputs, and publishes snapshots
and patches. Cache scans and reconnects preserve retained history. WebSocket sends use cached
feature publications and never hold the minute-buffer lock.

Workers log their names when shutdown takes over five seconds. Cancellable services have a
ten-second deadline; writers and the final persistence phase have a 120-second drain deadline.
A writer timeout fails shutdown without aborting its in-flight write, publishing a successful final
checkpoint, or starting the next market. A blocked OS write may still outlive its asynchronous wait;
the timeout is not a promise that the operating system can safely interrupt disk I/O.

Measure reconstruction with:

```sh
cargo test -p backend measure_history_reconstruction_cost -- --ignored --nocapture
```

The fixture compares a 19-day rebuild with an hour plus carry context. It is a local synthetic
measurement, not an exchange-download or end-to-end loading benchmark. Production metrics include
`history_reconstruction_ms`, `history_reconstructed_rows_total`, `history_published_rows_total`,
and `history_published_bytes_total`, labeled by symbol. Debug `history.published` events include
ranges, rows, bytes, and duration. Use these to assess CPU and wire savings independently of the
archive provider's rate limit.

## Durable research inputs

See [the research contract](../docs/research-data-contract.md) for journal schema 2, dataset exports,
as-of/revision APIs, and the shared feature package. Legacy compact `StoredTrade` files remain
compatible display/recovery storage; `research/six-venues/events` is the authoritative identified input journal.

The server feature publisher requires Node 22.13+ or 24+ at runtime. It supervises one worker per
initialized market, publishes a headless 5m decision view, and serves revisioned chart features on
demand. Browser clients no longer receive raw minutes for local feature execution. See the
[server publication contract](../docs/research-data-contract.md#server-feature-publication) for
subscriptions, failure behavior, resource bounds, and exact replay inputs.
