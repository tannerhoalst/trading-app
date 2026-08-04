# Bitcoin Market Observatory

A self-hosted, read-only Bitcoin market-data system designed for continuous operation on a
Raspberry Pi. It collects Binance spot and perpetual-futures data, derives execution-oriented
signals, persists raw trades, and streams a compact dashboard to a browser.

This is decision-support software, not an automated trading system. It does not place orders or
provide investment advice.

## Current scope

| Area | Status |
| --- | --- |
| Binance spot and perpetual trade ingestion | Working |
| One-minute OHLCV, tape speed, premium, open interest, and perp/spot imbalance | Working |
| Reconnection, bounded pipelines, gap detection, and daily reconciliation | Working |
| JSONL persistence and paginated REST reads | Working |
| Browser dashboard with canvas rendering and higher-timeframe aggregation | Working |
| Strategy metrics from Pecker's dashboard specification | Partially implemented; see [strategy status](docs/strategy-status.md) |
| Automated dashboard screenshots and phone delivery | Planned |
| Multi-symbol support and order execution | Out of scope |

## Architecture

```text
Binance spot streams ───┐
                       ├─> bounded ingestion pipelines ─> candle/metric engine
Binance futures streams ┘              │                         │
                                      │                         ├─> WebSocket :3001
                                      └─> JSONL storage          └─> REST API :3000
                                                                         │
                                                                    Svelte dashboard
```

The Rust crate owns ingestion, state, persistence, and the wire contracts. The Svelte app is a
thin visualization client. Data collection remains useful even when no browser is connected.

## Development

Prerequisites: Rust 1.85 or newer and Node.js 22 or newer.

```bash
# Backend: build and run all tests from the repository root
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features
cargo run -p backend

# Frontend
cd frontend
npm ci
npm run lint
npm test
npm run dev
# npm run build writes a static site to frontend/build/
```

The backend reads `backend/config.toml` when launched from the repository root. Set
`CONFIG_PATH` to use another file. The checked-in configuration binds only to loopback; review
the security settings before exposing a Raspberry Pi on a network.

The frontend derives its WebSocket host from the page URL and connects to port `3001`. Set
`VITE_WS_URL` when the backend is hosted elsewhere:

```bash
VITE_WS_URL=wss://market-data.example.com/ws npm run dev
```

## Service endpoints

| Endpoint | Purpose |
| --- | --- |
| `ws://127.0.0.1:3001/ws` | Historical snapshot followed by live metric events |
| `http://127.0.0.1:3000/api/status` | Collector and storage status |
| `http://127.0.0.1:3000/api/trades/*` | Bounded, paginated raw-trade queries |
| `http://127.0.0.1:3000/health` | Health report |
| `http://127.0.0.1:9090/metrics` | Prometheus metrics |

## Documentation

| Document | Purpose |
| --- | --- |
| [Pecker dashboard specification](backend/pecker_dashboard.pdf) | Authoritative strategy source |
| [Strategy status](docs/strategy-status.md) | Implemented metrics, proxies, and remaining work |
| [Backend contracts](backend/docs/contracts.md) | REST, WebSocket, storage, and buffer invariants |
| [Metrics audit](backend/docs/metrics_audit.md) | Instrumentation sources and known gaps |
| [Raspberry Pi runbook](scripts/PI_SETUP.md) | Deployment, VPN, service, and update procedure |

## Repository layout

```text
backend/                  Rust collector, analytics, persistence, and APIs
frontend/                 SvelteKit dashboard and custom canvas chart engine
docs/                     Strategy coverage and engineering decisions
scripts/                  Raspberry Pi deployment runbook
```

## Engineering expectations

- Keep exchange input validation and wire schemas explicit.
- Prefer bounded queues and observable data loss over hidden unbounded growth.
- Add a regression test for every corrected market-data or timestamp bug.
- Do not describe a strategy as implemented until its source, formula, reset policy, and UI are
  all present and tested.
- Never commit exchange credentials or notification tokens.
