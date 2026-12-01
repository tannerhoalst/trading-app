# Bitcoin Market Observatory

Bitcoin trades around the clock across exchanges that report prices, volumes, and positions in different formats. Bitcoin Market Observatory brings public data from six exchanges into one live dashboard and records what the collector knew at each point in time. You can watch a move unfold, then replay it to see whether the same data would have produced the same indicators.

The dashboard pairs Binance perpetual futures candles with cross-exchange measures of trading activity, open interest (outstanding contracts), and funding rates. For Bitcoin, you can also inspect the balance of bids and asks and how it changed during a move. The application is read-only. The research lab simulates orders and fills. [Dashboard preview with test data](artifacts/orderbook/chart.png)

## How the system works

```mermaid
flowchart LR
    A[Public exchange feeds] --> B[Rust collector]
    B --> C[Local journals]
    C --> D[Live feature publisher]
    D -->|WebSocket| E[Svelte dashboard]
    C --> F[Point-in-time export]
    F --> G[Offline replay and paper simulation]
```

- **Combining feeds.** Adapters for Binance, Bybit, OKX, Hyperliquid, Kraken, and Coinbase convert venue-specific messages and quantities into common units. Coinbase contributes spot trades only. The collector tracks freshness per venue. For example, aggregate open interest requires fresh readings from all five perpetual venues so a disconnected exchange cannot look like a sudden drop in positions. [Exchange adapters](backend/src/exchanges/) · [Indicator definitions](docs/indicators.md)
- **Replaying what was known.** A corrected candle can change yesterday’s chart. The Rust service appends the correction as a new revision and records when it became durable. Replay at an earlier cutoff still sees the original value. The live publisher and offline compiler use the same feature engine, so both apply the same formulas to those revisions. [Journal and replay contract](docs/research-data-contract.md) · [Shared feature engine](packages/market-features/)
- **Reconstructing the Bitcoin order book.** The collector buffers Binance depth updates while it fetches a snapshot, then checks the update sequence as it rebuilds bids and asks. A sequence gap invalidates the book and triggers a fresh snapshot. In a 65-second live check, replay reproduced the exact order-book features for **all 33 eligible samples** using only the records available at each cutoff. [Reconstruction code](backend/src/orderbook/) · [Live check](artifacts/orderbook/live-qualification.json) · [Replay results](artifacts/orderbook/decision-replay.json)

## Try an offline replay

From the repository root, run the synthetic market demo with Node.js 22 (22.13 or later) or Node.js 24+. It needs no exchange connection or package installation.

```bash
work=$(mktemp -d)
node packages/trading-lab/cli.mjs demo --output "$work/demo"
node packages/trading-lab/cli.mjs verify --run "$work/demo/base-trend"
```

The demo runs six benchmark strategies against the same inputs, then repeats them with higher costs and latency. The final command replays the baseline trend strategy and reports `"passed": true` when its decisions and accounting match the original run. To inspect real inputs, the repository also includes a two-hour BTC recording with 28,759 best-bid/ask observations and two disconnects. [Recorded dataset and reproduction steps](artifacts/training-readiness/btc-20261128/README.md) · [Research lab](packages/trading-lab/README.md)

## Run the live dashboard

On Linux, use Node.js 22.17+ on the 22.x line or Node.js 24+, Rust 1.89+, npm, Bash, `setsid`, and network access to the public exchanges. Run these commands from the repository root.

```bash
npm ci --prefix frontend
./scripts/dev.sh
```

Open the dashboard at <http://127.0.0.1:5173/>. The first launch builds the Rust release binary. On the BTC chart, enable **Chart settings → Order book / order flow** to see how bid and ask depth changes alongside price. Press `Ctrl+C` to stop both services.

By default the service collects BTC even with the browser closed and saves history under `trade_data/`. The dashboard also supports Ethena (ENA). To collect it, add `ENAUSDT` to `collection.instruments` and restart. For a headless deployment, the Rust service can serve the compiled dashboard on a Raspberry Pi. [Configuration](backend/config.toml) · [Raspberry Pi setup](RASPBERRY_PI_SETUP.md)

## Explore the implementation

| Area | Where to look |
| --- | --- |
| Service lifecycle, recovery, HTTP and WebSocket APIs | [Backend guide](backend/README.md) |
| Canvas chart rendering, scaling, and interaction | [Chart implementation](frontend/src/lib/chart/) |
| Chronological model evaluation and simulated execution costs | [BTC model study](docs/automated-trading/linear-leaf-gbdt.md) |
| Rust tests, replay checks, and Playwright browser tests | [CI workflow](.github/workflows/ci.yml) |
