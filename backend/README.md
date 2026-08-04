# Backend

Rust service for the Bitcoin Market Observatory. It owns Binance connectivity, validation,
aggregation, persistence, historical enrichment, health reporting, and the versioned WebSocket
contract consumed by the dashboard.

## Responsibilities

- Ingest BTCUSDT spot trades, perpetual trades, book updates, mark prices, liquidations, and open
  interest.
- Build canonical one-minute candles and the Pecker-derived decision metrics.
- Bootstrap paired spot/perpetual kline history and five-minute open-interest history.
- Persist raw events, completed live metric rows, and cumulative metric checkpoints.
- Serve bounded REST queries, health and Prometheus endpoints, and WebSocket schema v2.

The service is read-only with respect to the exchange. It has no order-placement path.

## Run locally

From the repository root:

```bash
cargo run -p backend
```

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

- Hourly JSONL trade and book-ticker partitions
- `flow_metrics.v2.json`, the current cumulative metric checkpoint
- `minute_metrics.v1.<session>.jsonl`, append-only completed live metric rows

Historical rows carry field-level provenance. Exchange history remains authoritative for closed
OHLCV and reconstructable flow metrics; locally persisted live rows enrich event-only fields after
restart. Missing history is represented as unavailable, never as fabricated zeroes.

## Configuration policy

`config.toml` is authoritative for exchange URLs, symbol, reconnect behavior, storage, server
binding, metric formulas, and lifecycle boundaries. Environment variables are deployment
overrides, not a second configuration source. Keep `config.example.toml` synchronized whenever a
configuration field is introduced or renamed.

Production deployment and VPN setup are documented in [../scripts/PI_SETUP.md](../scripts/PI_SETUP.md).
