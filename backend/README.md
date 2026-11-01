# Backend

Rust service for the Bitcoin Market Observatory. It owns public connectivity to Binance, Bybit,
OKX, and Hyperliquid, plus normalization, aggregation, persistence, historical
enrichment, health reporting, and the versioned WebSocket contract consumed by the dashboard.

## Responsibilities

- Aggregate each market’s spot/perpetual taker flow and base-asset-normalized perpetual open interest across all four
  venues; retain Binance order-book, candle, and liquidation feeds.
- Weight perpetual prices, premium, and funding by fresh base-asset open interest;
  keep CVD, liquidations, and total OI as sums. Rolling deviation bands use candle OHLCV in the frontend.
- Build canonical one-minute candles and the Pecker-derived decision metrics.
- Bootstrap paired spot/perpetual kline history and five-minute open-interest history.
- Persist raw events, completed live metric rows, and cumulative metric checkpoints.
- Serve bounded REST queries, health and Prometheus endpoints, and WebSocket schema v14.

The backend supplies aligned `trade_delta` minute totals and legacy weekly cumulative counters.
The Open Interest background is calculated in the frontend from those minute totals, using a
1,440-candle population z-score and a transparent +/-1 region. Its opacity gradually approaches
50%; neither z-scores nor background colors are persisted or sent by the backend. See the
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
Markets initialize lazily when first opened. Only the selected chart collects live data and downloads
history; switching charts pauses the previous market. BTC uses the existing storage root; ENA uses its `markets/ENAUSDT/` subdirectory.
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
No fixed Raspberry Pi CPU count is imposed. Provider request throttles and selected-chart-only history
downloads apply on every machine. Historical downloads wait for a chart connection and never
advance automatically to unselected pairs. Live collection also waits for selection. Only one pair's
exchange sockets, REST polling, liquidation subscriptions, and ingest workers run at a time. A switch
cancels the old network tasks and joins their children before starting the latest selected pair.
Closing all chart connections stops live collection; a headless process stays idle. Market storage,
checkpoint restoration, local-history loading, and background persistence initialize once, on the
first chart connection for that pair. Startup and shutdown do not access an unseen pair's files.
HTTP health inspection reports `idle` for unopened pairs; data/admin endpoints return HTTP 503 until
the chart initializes, while admin authentication remains enforced. Inspection never initializes a
market. Local caches and
saved chart state remain available. The latest connected chart controls selection with multiple clients.

The optional `deploy/raspberry-pi/config.toml` keeps its separate compact settings. Explicit values
in existing custom configurations continue to take precedence over generated desktop defaults.

Spot and futures persistence wait asynchronously for space in the bounded disk-writer queue.
Historical bursts therefore slow ingestion while the writer catches up instead of discarding
trades after a short timeout. Real disk-write errors remain visible in logs and storage health.

Spot gap detection uses the trade ID in [Binance's raw trade stream](https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams#trade-streams).
A quiet interval with consecutive IDs does not trigger recovery. Missing IDs, startup recovery,
and reconnections fetch historical trades only for the selected chart, including gaps shorter than a second. These
recovery jobs restore raw history; authoritative indicator backfill remains separate. Market
symbols in recovery logs identify which coin is loading. Successful backfill `INFO` messages
are normal progress reports. Selection is checked before every raw-trade recovery request/retry and
legacy open-interest history page. A request already in flight may finish after switching charts;
unselected recovery skips new requests without blocking live connections or tripping the API breaker.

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
paused in health details; they do not retain old live-freshness flags. Existing disk data is retained,
but periods spent on another chart are not collected live. Available historical data fills gaps when
returning to a pair.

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
- `indicator_state.v4.json`, the aggregate CVD checkpoint
- `minute_metrics.v7.<session>.jsonl`, append-only completed live indicator rows

Historical rows carry field-level provenance. Exchange history remains authoritative for closed
OHLCV; locally persisted live rows enrich aggregate indicator fields after
restart. Missing history is represented as unavailable, never as fabricated zeroes.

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
