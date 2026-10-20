# Bitcoin Market Observatory

A local Bitcoin and Ethena market-data dashboard built with Rust and Svelte. Binance remains the authoritative
price-candle feed, while live spot trades, perpetual trades, perpetual prices, and open interest are
aggregated across Binance, Bybit, OKX, and Hyperliquid.

The application is read-only. It does not place trades.

## Requirements

- Network access to the configured public exchange endpoints
- Rust 1.88 or newer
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

Press `Ctrl+C` to stop both services.

Use the market selector in the header to switch between **Bitcoin — BTC/USDT Perp** and
**Ethena — ENA/USDT Perp**. Both markets collect continuously and independently backfill the
same historical inputs. Binance perpetual candles remain the price source for the selected coin.
Bitcoin keeps its existing `trade_data/` files; Ethena saves its history, checkpoints and archive
cache under `trade_data/markets/ENAUSDT/`. First-time ENA history fills progressively.

The top-level `markets = ["BTCUSDT", "ENAUSDT"]` configuration enables both markets. Each WebSocket
connection selects one market with `/ws?symbol=ENAUSDT`; `/ws` retains the configured default.
Open interest is measured in the selected base asset (BTC or ENA). ENA prices retain five decimals.
The historical download throttle is shared across markets, so initial backfill takes longer with
both enabled. Missing archives remain gaps; downloaded history is reused after restart.


The first launch may take longer while Rust compiles the optimized backend. Later launches reuse
the build cache. The script does not connect or disconnect the VPN; connect it before starting.

For an always-on ARM64 collector that survives logout and serves the compiled dashboard itself, see
the [complete Raspberry Pi setup guide](RASPBERRY_PI_SETUP.md). The shorter
[deployment reference](deploy/raspberry-pi/README.md) documents the production profile itself.

## Configuration

Backend settings are in [`backend/config.toml`](backend/config.toml). Runtime market data is stored
in `trade_data/` and is preserved between launches.

The combined OI/CVD pane plots aggregate open interest in the selected base asset as a white line over a perp-minus-spot
CVD imbalance background. Following the PDF's Perp Imbalance Meter, cumulative perp CVD minus spot
CVD is normalized against its observed minimum and maximum over the latest 1,440 candles of the
selected timeframe, or fewer when available history is shorter.
Muted red is positive and teal negative, with background opacity `0.45 × abs(score)^1.5` and
gradients between candle centers. This visual styling adds no EMA or score delay. Partial history
is usable immediately without a warm-up label; a flat range is transparent. Chart history and backfill
remain fourteen days. OI accepts only samples with fresh values from all four venues.
Funding uses
each candle's fresh base-asset open-interest weights and an eight-hour rate equivalent, shown as green/red
lines with a subdued gradient fill between the curve and zero in the bottom pane. The middle pane shows aggregate spot/perpetual trade counts per candle
as a thin orange tape-speed line. The three lower panes have equal heights.
On startup, the backend automatically backfills the previous fourteen days in the background using
Binance's public candle/OI endpoints and free CryptoHFTData archives for the other inputs.
Validated hourly summaries are cached on disk and reused on restart. Historical OI and the OI
profile are sampled; missing or rejected data stays unavailable. See the
[backfill details](docs/indicators.md#historical-availability) for coverage and validation limits.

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

## Backend layout

The backend remains one Rust service. Code is grouped by responsibility under `backend/src/`:

| Directory | Responsibility |
| --- | --- |
| `app/` | Configuration, CLI commands, shared state, worker supervision, startup and shutdown |
| `domain/` | Exchange-neutral trades, candles, provenance, funding/liquidation observations, and time helpers |
| `exchanges/` | Binance, Bybit, OKX, and Hyperliquid protocols, parsing, metadata, and unit conversion |
| `ingestion/` | Live feed orchestration and aggregation of normalized observations |
| `indicators/` | Candle calculations, shared band formulas, and the OI profile |
| `history/` | Local restoration, remote price bootstrap, archive providers, validation, caching, and reconstruction |
| `storage/` | Raw trade files, completed minute rows, checkpoints, and the rolling minute buffer |
| `api/` | HTTP routes, authentication, frontend WebSocket protocol, and publishing |

Binance has a directory because its connector includes trade pipelines, connection recovery,
REST history, and reconciliation. The other exchanges have their own modules alongside it.
Common market state and frontend messages belong to `app/` and `api/`, respectively.

Startup restores local minute files before starting live feeds. Remote price and indicator
history loads independently in background jobs, so an exchange API outage cannot prevent local
history from appearing. A shared supervisor owns the workers; an unexpected service exit or panic
triggers shutdown and a nonzero process exit so the service manager can restart it. Shutdown joins
workers before the final checkpoint, and periodic/final saves use the same writer and persistence
cursor. Minute rows are saved to the weekly partition for their own timestamp.

The `/health/detailed` response includes per-venue market freshness, funding freshness, liquidation
subscription availability, indicator persistence, and archive-backfill status. Archive gaps remain
visible in health and provenance without changing the frontend's immediate-display behavior.
This restructure keeps existing configuration, saved-file schemas, and WebSocket schema 14.

## Experimental flow background

The Open Interest pane defaults to **Flow exhaustion**. The selector above the chart
also offers **Original CVD** for visual comparison. Cyan marks an oversold setup, red
an overbought setup, and black means no setup (or unavailable history, indicated in
the legend). Triangles mark subsequent price/flow confirmation on closed candles;
the current candle's background remains provisional.

On a 5-minute chart, the detector divides the last hour's signed quote delta by
the corresponding total quote volume separately for spot and perpetual markets.
It compares the pressure spread with the preceding three days (minimum 12 hours
of observations, standard-deviation floor 0.03). A setup requires a spread excursion
of at least one standard deviation, an absolute spread of at least 0.03, and price
at least one deviation from a six-hour Binance volume-weighted mean. The price
deviation is floored by average true range. Perp pressure must have the expected
sign, and spot must be neutral/supportive or improving against the move.

A setup can confirm within 30 minutes when price closes beyond the preceding
three candles' high/low and the spread improves by at least 0.03. There is a one-hour
confirmation cooldown. On coarse timeframes, minimum candle counts expand these
windows. Defaults are in `frontend/src/lib/indicators/flowExhaustion.js`.

Optional `trade_delta.perp_volume` and `spot_volume` fields preserve matching
denominators through live collection, persistence and archive reconstruction.
Legacy records remain readable. Archive enrichment replaces a legacy delta/volume
bundle together; new-format live observations retain precedence. Missing flow
history stays unavailable until the one-hour observation window is populated;
no volume is inferred from price candles. Cached archive volumes can restore older
history without another download. After upgrading, restart the backend to expose
these fields. This is a visual research indicator, not a performance-validated strategy.
