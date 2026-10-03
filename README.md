# Bitcoin Market Observatory

A local Bitcoin market-data dashboard built with Rust and Svelte. Binance remains the authoritative
price-candle feed, while live spot trades, perpetual trades, perpetual prices, and open interest are
aggregated across Binance, Bybit, OKX, and Hyperliquid.

The application is read-only. It does not place trades.

## Requirements

- Network access to the configured public exchange endpoints
- Rust 1.85 or newer
- Node.js 22 or newer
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

Press `Ctrl+C` to stop both services.

The first launch may take longer while Rust compiles the optimized backend. Later launches reuse
the build cache. The script does not connect or disconnect the VPN; connect it before starting.

For an always-on ARM64 collector that survives logout and serves the compiled dashboard itself, see
the [complete Raspberry Pi setup guide](RASPBERRY_PI_SETUP.md). The shorter
[deployment reference](deploy/raspberry-pi/README.md) documents the production profile itself.

## Configuration

Backend settings are in [`backend/config.toml`](backend/config.toml). Runtime market data is stored
in `trade_data/` and is preserved between launches.

The combined OI/CVD pane plots aggregate open interest in BTC as a white line over a rolling
7-day perp-minus-spot trade imbalance background. Red is positive and teal negative, with opacity
equal to the score's absolute value. The score compares the final cumulative delta with the
minimum and maximum of the same path, including its starting zero. It uses whatever history is
available within the last seven days and displays immediately, without a warm-up label. OI accepts only samples with fresh values from all four venues.
Funding uses
each candle's fresh BTC open-interest weights and an eight-hour rate equivalent, shown as green/red
bars. Liquidation bars show shorts in green above zero and longs in red below zero, with separate
reported dollar totals per candle for USDT-margined BTC contracts only; muted bars indicate partial data.
Binance remains the source of reconstructed historical candles because the other venues do not all
offer equivalent public taker-flow history.

The strategy specification is [`backend/pecker_dashboard.pdf`](backend/pecker_dashboard.pdf).
Indicator formulas and interpretation are documented in
[`docs/indicators.md`](docs/indicators.md).
Implementation coverage is tracked in [`docs/strategy-status.md`](docs/strategy-status.md).

The staged proposal for extending the read-only observatory into a research, simulation, and
guarded automated-trading system is in
[`docs/automated-trading/`](docs/automated-trading/README.md). Its ordered implementation backlog is
[`docs/automated-trading/todo.md`](docs/automated-trading/todo.md).

Dependency maintenance uses Dependabot update PRs, CI checks, and a daily npm security audit.
Compatible updates can auto-merge once the required GitHub settings are enabled; Pi deployment
remains manual. See [automatic dependency maintenance](RASPBERRY_PI_SETUP.md#automatic-dependency-maintenance)
for the one-time setup.
