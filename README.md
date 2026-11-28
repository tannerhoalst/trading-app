# Bitcoin Market Observatory

A local Bitcoin and Ethena market-data dashboard built with Rust and Svelte. Binance remains the authoritative
price-candle feed, while live spot trades, perpetual trades, perpetual prices, and open interest are
aggregated across Binance, Bybit, OKX, Hyperliquid, Coinbase, and Kraken.

The application is read-only. It does not place trades.

## Requirements

- Network access to the configured public exchange endpoints
- Rust 1.89 or newer
- Node.js 22.13+ or 24+
- Linux with Bash and `setsid`

## First-time setup

Install the frontend dependencies once:

```bash
cd frontend
npm ci
cd ..
```

## Run the application

From the repository root, run:

```bash
./scripts/dev.sh
```

The script builds and launches both the Rust backend and Svelte frontend. It prints their logs and
all local addresses in the same terminal.

Open the dashboard at:

```text
http://127.0.0.1:5173/
```

Press `Ctrl+C` to stop both services and save the backend's final state. Closing the terminal
also triggers cleanup. The launcher allows up to 10 seconds for graceful shutdown, then stops
any remaining processes it launched so they cannot keep the ports occupied.

Use the market selector in the header to switch between **Bitcoin — BTC/USDT Perp** and
**Ethena — ENA/USDT Perp**. Service mode collects BTC continuously, including historical recovery,
regardless of the selected chart. Add ENA to `collection.instruments` to collect it as well.
Binance perpetual candles remain the price source for each coin.
Bitcoin keeps its existing `trade_data/` files; Ethena saves its history, checkpoints and archive
cache under `trade_data/markets/ENAUSDT/`. First-time ENA history fills progressively.

The top-level `markets = ["BTCUSDT", "ENAUSDT"]` configuration enables both markets. Each WebSocket
connection selects one market with `/ws?symbol=ENAUSDT`; `/ws` retains the configured default.
Open interest is measured in the selected base asset (BTC or ENA). ENA prices retain five decimals.
Historical downloads are restricted to configured service subscriptions. Missing
archives remain gaps; downloaded history is reused after restart.


The first launch may take longer while Rust compiles the optimized backend. Later launches reuse
the build cache. The script does not connect or disconnect the VPN; connect it before starting.

For an ARM64 backend service that survives logout and serves the compiled dashboard itself, see
the [complete Raspberry Pi setup guide](RASPBERRY_PI_SETUP.md). The shorter
[deployment reference](deploy/raspberry-pi/README.md) documents the production profile itself.

## Configuration

Backend settings are in [`backend/config.toml`](backend/config.toml). Runtime market data is stored
in `trade_data/` and is preserved between launches.

The checked-in configuration and generated defaults target a desktop PC:

| Setting | Desktop default | Purpose |
| --- | --- | --- |
| `performance.memory_limit_mb` | 8192 MiB (8 GiB) | Whole-backend RAM warning threshold; no reservation or hard cap |
| `performance.channel_buffer_size` | 8192 entries | Bounded ingestion/live-update queues for bursts |
| `storage.buffer_size` | 8192 trades | Per-writer queue capacity and maximum write batch |
| `storage.flush_interval_secs` | 5 seconds | Periodic raw-trade flush when the batch is not full |

`./scripts/dev.sh` already builds the optimized release backend. Runtime workers use the available
CPU cores automatically; no Raspberry Pi CPU limit is imposed. Extra RAM provides room for both
markets and their history caches, while the shared archive-provider throttle still controls download
speed. Collection follows `collection.instruments`, which defaults to BTC only. Restart the launcher to apply configuration
changes. The optional Pi deployment uses its own compact configuration.

Open Interest shows green increases and red decreases from zero. Its background scores
verified closing OI against the trailing 1,440 chart candles. Tape Speed shades cumulative
perp-minus-spot CVD imbalance over the same lookback.
Its actual z-score controls brightness: values within +/-1 are transparent; positive deviations
beyond +1 are red and negative deviations beyond -1 are cyan. With `s = max(0, abs(z) - 1)`,
opacity is `0.5 × s / (1 + s)`, approaching 50% without a hard z-score cap or normalization
against window extremes. Each candle retains its own historical score; gradients between
centers preserve the neutral region and add no EMA or score delay. Partial history remains
usable immediately; flat windows are transparent. Fourteen displayed days have five additional
days of hidden warmup context.
OI accepts only samples with fresh values from all six venues.
The lower panes are Open Interest, Tape Speed, and Funding Rate, with equal heights.
Funding uses fresh base-asset open-interest weights and an eight-hour rate equivalent. Its thin line
is green above zero and red below zero, with no shaded fill; each candle retains its closing estimate.
Tape Speed restores the original combined spot/perpetual trade count per displayed candle, with
an orange one-physical-pixel line. Counts sum across the selected timeframe; missing
counts break the line. Premium Index data remains calculated and retained but has no chart pane.
For each subscribed instrument, the backend backfills fourteen displayed days plus hidden price/trade-flow
warmup in the background using
Binance's public candle/OI endpoints and free CryptoHFTData archives for the other inputs.
Validated hourly summaries are cached on disk and reused on restart. Historical OI and the OI
profile are sampled; missing or rejected data stays unavailable. See the
[backfill details](docs/indicators.md#historical-availability) for coverage and validation limits.

The original reference is [`backend/pecker_dashboard.pdf`](backend/pecker_dashboard.pdf);
current behavior deliberately differs, including the CVD z-score background.
Indicator formulas and interpretation are documented in
[`docs/indicators.md`](docs/indicators.md).
Implementation coverage is tracked in [`docs/strategy-status.md`](docs/strategy-status.md).

The staged proposal for extending the read-only observatory into a research, simulation, and
guarded automated-trading system is in
[`docs/automated-trading/`](docs/automated-trading/README.md). Its ordered implementation backlog is
[`docs/automated-trading/todo.md`](docs/automated-trading/todo.md).

Dependency maintenance uses Dependabot update PRs, CI checks, and a daily npm security audit.
Compatible updates can auto-merge once the required GitHub settings are enabled; Pi deployment
remains manual. See the [Dependabot configuration](.github/dependabot.yml) and
[auto-merge workflow](.github/workflows/dependabot-automerge.yml) for the configured policy.

## Backend layout

The backend remains one Rust service. Code is grouped by responsibility under `backend/src/`:

| Directory | Responsibility |
| --- | --- |
| `app/` | Configuration, CLI commands, shared state, worker supervision, startup and shutdown |
| `domain/` | Exchange-neutral trades, candles, provenance, funding observations, and time helpers |
| `exchanges/` | Binance, Bybit, OKX, Hyperliquid, Coinbase, and Kraken protocols, parsing, metadata, and unit conversion |
| `ingestion/` | Live feed orchestration and aggregation of normalized observations |
| `indicators/` | Candle calculations, shared band formulas, and the OI profile |
| `history/` | Local restoration, remote price bootstrap, archive providers, validation, caching, and reconstruction |
| `storage/` | Raw trade files, completed minute rows, checkpoints, and the rolling minute buffer |
| `api/` | HTTP routes, authentication, frontend WebSocket protocol, and publishing |

Binance has a directory because its connector includes trade pipelines, connection recovery,
REST history, and reconciliation. The other exchanges have their own modules alongside it.
Common market state and frontend messages belong to `app/` and `api/`, respectively.

Service mode initializes `collection.instruments` at startup, restores their state, and starts live
feeds and historical recovery without a browser. The default subscription is BTCUSDT. Chart
connections cannot stop or redirect these feeds. Other configured display markets initialize their
saved chart state on first view but collect nothing until explicitly subscribed. BTC keeps its
existing root; ENA uses `markets/ENAUSDT/`.

Use `backend --collect BTCUSDT,ENAUSDT` to override subscriptions, or explicitly choose
`backend --collection-mode on_demand` for the previous chart-driven lifecycle. On-demand mode is
intended for interactive viewing and must not supply an autonomous bot. Both modes retain shared
provider throttles and bounded ingestion queues.

The [research data contract](docs/research-data-contract.md) documents the durable event journal,
point-in-time queries, immutable dataset exports, shared feature engine, and operational evidence.

Exchange API outages cannot prevent local history from appearing. A shared supervisor owns the workers; an unexpected service exit or panic
triggers shutdown and a nonzero process exit so the service manager can restart it. Shutdown joins
workers before the final checkpoint, and periodic/final saves use the same writer and persistence
cursor. Minute rows are saved to the weekly partition for their own timestamp.

The `/health/detailed` response includes per-venue market freshness, funding freshness, indicator persistence, and archive-backfill status. Archive gaps remain
visible in health and provenance without changing the frontend's immediate-display behavior.
The six-venue aggregate starts a new checkpoint, minute history, and research journal. Existing configuration files load using the new feed defaults. Research journal schema 2 requires a stopped-writer backup before migration; see the research contract. Chart protocol schema 19 uses explicit
millisecond timestamps and revisioned computed feature snapshots and patches; rebuild
backend and frontend together. See [backend architecture](backend/README.md#state-ownership-history-updates-and-shutdown).

## CVD background

The Tape Speed background uses cumulative perpetual CVD minus cumulative spot CVD,
centered on its trailing 1,440-candle mean. On the 5-minute chart this spans five days.
The actual z-score controls opacity: within +/-1 is transparent, beyond +1 is red, and below
-1 is cyan. With `s = max(0, abs(z) - 1)`, opacity is `0.5 × s / (1 + s)`:
25% at |z|=2, about 33% at |z|=3, and gradually approaching 50%. There is no normalization
against the window maximum. Each candle uses only its own trailing history, including hidden
warmup candles. Missing observations remain unavailable. A persistent trend can still produce
an extended stretch of one color. See the [complete definition](docs/indicators.md#aggregate-cvd)
for population variance, missing data, timeframe behavior, and rendering details.

Binance BTC perpetual order-book collection now runs with the BTC service subscription. Enable **Chart settings → Order book / order flow** for server-computed OBI and OFI panes. See [order-book collection, historical import and decision replay](docs/order-book.md) for configuration, immutable datasets, measured checks and data limitations.
