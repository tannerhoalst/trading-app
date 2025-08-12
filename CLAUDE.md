# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

A real-time cryptocurrency trading data platform that collects, stores, and visualizes Bitcoin trading data from Binance. Built for 24/7 operation on a Raspberry Pi with a web-based frontend for monitoring.

### Key Components

- **Frontend**: SvelteKit application with custom Canvas-based charting for real-time visualization
- **Backend**: High-performance Rust server with WebSocket streams and REST API
- **Storage**: Persistent JSONL file storage with automatic data recovery
- **Deployment**: Optimized for Raspberry Pi with nginx reverse proxy and Tailscale remote access

## Architecture

### Data Flow
```
Binance WebSocket → Rust Backend → Storage (JSONL)
                            ↓
                    WebSocket Server
                            ↓
                    Frontend (Chart.svelte)
```

1. Backend connects to Binance spot & futures WebSocket streams
2. Processes trades with technical indicators (volume delta, deviation bands, tape speed)
3. Stores all trades to disk (JSONL format, organized by date/hour)
4. Broadcasts processed data to connected frontend clients
5. On restart, automatically loads and replays today's stored data

### Project Structure
```
trading-app/
├── backend/
│   ├── src/
│   │   ├── main.rs                 # Entry point, service initialization
│   │   ├── websocket/
│   │   │   ├── binance.rs         # Binance WebSocket client, data collection
│   │   │   └── outbound.rs        # WebSocket server for frontend
│   │   ├── math/
│   │   │   ├── rolling_week.rs    # 7-day rolling window calculations
│   │   │   ├── trades.rs          # Candlestick builder, trade processing
│   │   │   └── types.rs           # Data structures (TotalData, Candle, etc.)
│   │   ├── storage/
│   │   │   └── mod.rs             # Disk persistence, data recovery
│   │   └── router.rs              # REST API endpoints
│   └── README.md                   # Backend documentation
├── frontend/
│   ├── src/
│   │   ├── lib/
│   │   │   ├── trading-charts/    # Custom Canvas-based charting engine
│   │   │   ├── components/
│   │   │   │   ├── Chart.svelte   # Main chart component
│   │   │   │   └── ConnectionStatus.svelte # Connection indicator
│   │   │   └── config.js          # WebSocket configuration
│   │   └── routes/                # SvelteKit pages
│   └── package.json
├── scripts/
│   ├── pi_complete_setup.sh       # One-command Pi setup
│   ├── sync_from_pi.py           # Sync data from Pi to local
│   └── fetch_historical.py        # Backfill historical data
├── PI_SETUP.md                    # Raspberry Pi setup guide
└── CLAUDE.md                      # This file
```

## Development Commands

### Frontend (SvelteKit)
```bash
cd frontend
npm run dev          # Start development server
npm run build        # Production build
npm run preview      # Preview production build
npm run lint         # Run ESLint and Prettier checks
npm run format       # Format code with Prettier
```

### Backend (Rust)
```bash
cd backend
cargo run           # Run development server
cargo build         # Build project
cargo build --release  # Production build
```

### Data Management
```bash
# Sync data from Pi to local machine
python scripts/sync_from_pi.py --pi raspberrypi.local --today

# Continuous sync every 60 seconds
python scripts/sync_from_pi.py --pi raspberrypi.local --continuous 60

# Backfill historical data from Binance
python scripts/fetch_historical.py --hours 48
```

### Raspberry Pi Deployment
```bash
# One-command setup on Pi
./scripts/pi_complete_setup.sh

# Check collector status
ssh pi@raspberrypi.local ~/check_collector.sh

# Update deployment
ssh pi@raspberrypi.local ~/update_trading_app.sh
```

## Key Technical Details

### WebSocket Communication
- **Binance → Backend**: Two persistent WebSocket connections (spot & futures)
- **Backend → Frontend**: WebSocket server on port 3001 (`/ws` endpoint)
- **Data Format**: JSON messages with `TotalData` structure containing all indicators
- **Reconnection**: Automatic with exponential backoff

### Data Storage
- **Format**: JSONL (newline-delimited JSON)
- **Organization**: `trade_data/YYYY-MM-DD/trades_HH.jsonl`
- **Size**: ~170MB/day for BTC/USDT
- **Recovery**: On startup, loads and replays today's data
- **Persistence**: Flushes every 100 trades or 30 seconds

### Chart Rendering
- **Engine**: Custom Canvas-based implementation (no external charting libraries)
- **Components**: ChartCanvas (main), OverlayCanvas (crosshair), ScalingEngine (zoom/pan)
- **Indicators**: Volume delta, deviation bands, premium index, tape speed
- **Performance**: 60 FPS rendering with requestAnimationFrame

### REST API Endpoints
- `GET /api/status` - Service health and statistics
- `GET /api/trades/today` - Today's collected trades
- `GET /api/trades/date/:date` - Specific date (YYYY-MM-DD)
- `GET /api/trades/range?start=X&end=Y` - Date range query

## Technology Stack

- **Frontend**: Svelte 5, SvelteKit, Vite, TailwindCSS
- **Backend**: Rust 1.70+, Tokio (async runtime), Axum (web framework), tokio-tungstenite (WebSocket)
- **Storage**: File-based JSONL with automatic rotation
- **Deployment**: nginx (reverse proxy), systemd (service management), Tailscale (secure remote access)
- **Hardware**: Optimized for Raspberry Pi 4/5 (2GB+ RAM)

## Performance Characteristics

- **Memory Usage**: ~100-200MB on Raspberry Pi
- **CPU Usage**: <5% on Pi 4 during normal operation
- **Network**: ~1-2MB/s bandwidth for BTC/USDT streams
- **Storage**: ~170MB/day, ~5GB/month of trade data
- **Latency**: <10ms from Binance to storage
- **Reliability**: Auto-restart on failure, data recovery on startup