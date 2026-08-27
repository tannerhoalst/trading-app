# Backend

Rust service for the Bitcoin Market Observatory. It owns public connectivity to Binance, Bybit,
OKX, Bitget, MEXC, and Hyperliquid, plus normalization, aggregation, persistence, historical
enrichment, health reporting, and the versioned WebSocket contract consumed by the dashboard.

## Responsibilities

- Aggregate BTC spot/perpetual taker flow and BTC-normalized perpetual open interest across all six
  venues; retain Binance order-book, candle, and liquidation feeds.
- Calculate spot VWAP from rolling cross-venue trade volume, weight perpetual premium by venue
  open interest, and build deviation bands from all normalized perpetual trades.
- Build canonical one-minute candles and the Pecker-derived decision metrics.
- Bootstrap paired spot/perpetual kline history and five-minute open-interest history.
- Persist raw events, completed live metric rows, and cumulative metric checkpoints.
- Serve bounded REST queries, health and Prometheus endpoints, and WebSocket schema v10.

The service is read-only with respect to the exchange. It has no order-placement path.

## Run locally

From the repository root:

```bash
./scripts/dev.sh
```

This starts the backend and dashboard together. To run only the backend, use
`cargo run --release --locked -p backend`.

The default configuration is [config.toml](config.toml). Use `CONFIG_PATH` to select another
configuration and `TRADING_DATA_DIR` to override its storage directory.

```bash
CONFIG_PATH=backend/config.example.toml TRADING_DATA_DIR=/tmp/market-data \
  cargo run -p backend
```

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
- `indicator_state.v2.json`, the aggregate CVD and deviation-band checkpoint
- `minute_metrics.v5.<session>.jsonl`, append-only completed live indicator rows

Historical rows carry field-level provenance. Exchange history remains authoritative for closed
OHLCV; locally persisted live rows enrich aggregate indicator fields after
restart. Missing history is represented as unavailable, never as fabricated zeroes.

The live open-interest profile groups changes in aggregate BTC open interest by the contemporaneous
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
