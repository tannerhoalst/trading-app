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

Aggregate CVD begins with live public trades. Aggregate open interest is normalized to BTC and
drawn as blue/red candles with gray wicks. Only samples with fresh OI from all four venues enter
these candles; missing coverage cannot create a false wick.
Spot CVD (blue) and perpetual CVD (red) share one pane, each independently scaled from its
visible minimum (0%) to maximum (100%). Funding uses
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
