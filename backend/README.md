# Trading Data Backend

High-performance Rust backend for collecting and serving real-time cryptocurrency trading data from Binance.

## Features

### Core Features (Always Enabled)
- 🚀 **Real-time WebSocket streams** from Binance (spot & futures)
- 💾 **Persistent storage** - Never lose data, even on restarts
- 📊 **REST API** for historical data queries
- 🔄 **Enhanced auto-reconnection** with exponential backoff and gap filling
- 📈 **Technical indicators** - Volume delta, deviation bands, tape speed
- 🎯 **Memory efficient** - Runs on Raspberry Pi with 1GB RAM

### Professional Features (Default Since v0.2.0)
- 🛡️ **Circuit breakers** - Automatic failure protection for external services
- 📊 **Health monitoring** - Real-time health checks and system metrics
- 📈 **Prometheus metrics** - Production-grade observability
- 🔄 **Connection management** - Smart reconnection with gap detection
- 📝 **Structured logging** - JSON/Pretty/Compact output formats
- ⚙️ **Configuration management** - TOML-based config with environment overrides

## Architecture

```
┌─────────────────┐     ┌──────────────┐     ┌─────────────┐
│ Binance Streams │────▶│ Rust Backend │────▶│   Frontend  │
└─────────────────┘     └──────────────┘     └─────────────┘
                               │
                               ▼
                        ┌─────────────┐
                        │ Disk Storage │
                        │   (JSONL)    │
                        └─────────────┘
```

### Core Components

#### Circular Buffer (RollingWeeklyData)
- Maintains 10,080 data points (7 days of minute candles)
- Uses segment trees for O(log n) min/max queries
- Automatically recalculates relative values when extremes change
- Deduplicates candles by timestamp for historical playback

#### Relative Value Calculations
- **relative_tape_speed**: 0-100 scale, normalized by min/max
- **relative_perp_imbalance**: -1 to 1 scale, preserves sign
- **relative_open_interest**: 0-100 inverted scale (100 at max, 0 at min)
- **relative_premium**: 0-100 scale, normalized by min/max

#### WebSocket Communication
- **Live data channel**: Broadcasts latest candle every 20ms
- **Relative update channel**: Sends bulk updates when extremes change
- **Historical data**: Sends deduplicated candles to new clients

#### Data Flow
1. Binance WebSocket → Trade processing
2. Trades → CandlestickBuilder (60-second candles)
3. Candles → RollingWeeklyData (circular buffer)
4. Buffer → WebSocket broadcast to frontend
5. Extremes change → Relative update broadcast

### Data Contracts and Invariants
Formal schema and invariants live in `backend/docs/contracts.md`.

#### StoredTrade (storage + REST)
- `price` is a scaled integer (price * 1e2).
- `quantity` is a scaled integer (quantity * 1e8).
- `timestamp` is UNIX epoch milliseconds.
- `is_buyer_maker` reflects maker side at the exchange.
- JSONL files are append-only; pagination returns a stable, append-order view.

#### TotalData (WebSocket payloads)
- `candle_open_time` is UNIX epoch seconds aligned to the candle interval in historical payloads.
  Live timestamp units are documented in `docs/contracts.md` and normalized by the frontend.
- Relative metrics are normalized (`relative_*` in [0, 100], except imbalance in [-1, 1]).
- Open interest updates use the explicit buffer API and trigger relative recomputation.

#### Buffer invariants (RollingWeeklyData)
- Fixed capacity (7 days of candles by default); `len()` never exceeds `capacity()`.
- Candle timestamps are unique and deduplicated on insert.
- Buffer data is mutated through explicit APIs only (no public field access).

## Quick Start

```bash
# Development
cargo run

# Production build
cargo build --release

# Run with logging
RUST_LOG=info cargo run
```

## API Endpoints

### WebSocket Stream
```
ws://localhost:3001/ws
```
Streams real-time trading data with technical indicators.

#### Message Types

**Historical Data** (sent on connection):
```json
{
  "type": "historical",
  "data": [...],  // Array of TotalData objects
  "count": 123    // Number of unique candles
}
```

**Live Data** (every 20ms):
```json
{
  "total_data": { ... }  // Latest TotalData object
}
```

**Relative Updates** (when extremes change):
```json
{
  "type": "relative_update",
  "updates": [    // Array of relative value updates
    {
      "candle_open_time": 1234567890,
      "relative_tape_speed": 45.2,
      "relative_perp_imbalance": 0.3,
      "relative_open_interest": 72.1,
      "relative_premium": 88.5
    }
  ]
}
```

### REST API

#### Get Status
```http
GET /api/status
```
```json
{
  "status": "running",
  "uptime_seconds": 3600,
  "total_trades_today": 150000,
  "latest_trade_time": "2024-01-15T10:30:00Z"
}
```

#### Today's Trades
```http
GET /api/trades/today?limit=1000&offset=0
```

#### Historical Data
```http
GET /api/trades/date/2024-01-15
GET /api/trades/date/2024-01-15?limit=1000&offset=0
GET /api/trades/range?start=2024-01-01&end=2024-01-31&limit=1000&offset=0
GET /api/trades/export?start=2024-01-01&end=2024-01-31&limit=1000&offset=0
```

Pagination and bounds:
- `limit` defaults to 1000, max 10000
- `offset` defaults to 0
- date range max window is 31 days
- `include_total` defaults to true; set false to skip total counting for faster responses

Response fields:
- `total_available` is only complete when `total_complete` is true
- `next_offset` is computed from totals when available, otherwise it advances by `limit` if the page is full

#### Admin
```http
GET /admin
```

## Security and Ops Notes
- `/admin` and `/metrics` can be protected with tokens via `[security]`.
- Default bind is `127.0.0.1`; expose externally only behind a reverse proxy.
- Direct TLS is supported via `security.tls_cert_path` + `security.tls_key_path` (API/metrics/WS serve HTTPS/WSS).
- If binding to a non-loopback address without direct TLS, set `security.allow_insecure_http=true` only when a reverse proxy terminates TLS.

## Data Storage

Trades are stored in JSONL format:
```
trade_data/
├── 2024-01-15/
│   ├── trades_00.jsonl
│   ├── trades_01.jsonl
│   └── ...
└── 2024-01-16/
    └── ...
```

Each trade record:
```json
{
  "price": 43250.50,
  "quantity": 0.025,
  "is_buyer_maker": false,
  "timestamp": 1705321200000,
  "datetime": "2024-01-15T10:30:00Z"
}
```

## Configuration

### Configuration File (config.toml)
Copy `config.example.toml` to `config.toml` in the backend directory and adjust it:
```toml
[server]
host = "127.0.0.1"
port = 3000
ws_port = 3001
ws_lag_disconnect_threshold = 5

[binance]
spot_ws_url = "wss://stream.binance.com:9443/ws/btcusdt@trade"
futures_ws_url = "wss://fstream.binance.com/stream?streams=btcusdt@trade"
spot_api_base_url = "https://api.binance.com"
api_base_url = "https://fapi.binance.com"
reconnect_delay_ms = 500
max_reconnect_delay_ms = 30000

[storage]
data_dir = "trade_data"
buffer_size = 1000
flush_interval_secs = 30
fsync_on_flush = false

[monitoring]
log_level = "info"
log_format = "compact"  # json, pretty, or compact
metrics_enabled = true
metrics_port = 9090
health_check_interval_secs = 30

[security]
admin_token = "change-me"
metrics_token = "change-me"
allow_insecure_http = false
# tls_cert_path = "/etc/ssl/certs/trading-backend.pem"
# tls_key_path = "/etc/ssl/private/trading-backend.key"

[performance]
memory_limit_mb = 500
channel_buffer_size = 100
```

### Environment Variables
- `RUST_LOG` - Logging level (error, warn, info, debug, trace)
- `DATA_DIR` - Custom data directory (default: `trade_data`)
- `CONFIG_PATH` - Path to config.toml file
- `TRADING_ADMIN_TOKEN` - Token for /admin access
- `TRADING_METRICS_TOKEN` - Token for /metrics access
- `TRADING_ALLOW_INSECURE_HTTP` - Allow non-loopback HTTP binding without TLS (true/false)
- `TRADING_TLS_CERT_PATH` - TLS certificate path for direct HTTPS/WSS
- `TRADING_TLS_KEY_PATH` - TLS private key path for direct HTTPS/WSS

### WebSocket Settings
- Spot stream: `wss://stream.binance.com:9443/ws/btcusdt@trade`
- Futures stream: `wss://fstream.binance.com/stream`
- Reconnection delay: 5 seconds with exponential backoff

## Technical Indicators

The backend calculates in real-time:

1. **Candlesticks** (60-second intervals)
   - OHLC data for spot and futures
   - Volume aggregation

2. **Volume Delta**
   - Buy vs sell pressure
   - Cumulative delta tracking

3. **Deviation Bands**
   - Statistical price bands
   - Volatility measurement

4. **Premium Index**
   - Spot vs futures spread
   - Funding rate indicators

5. **Tape Speed**
   - Trade velocity metrics
   - Market activity indicators

## Project Structure

```
backend/
├── src/
│   ├── main.rs              # Entry point & server setup
│   ├── websocket/
│   │   ├── binance.rs       # Enhanced WebSocket client with reconnection
│   │   ├── binance_legacy.rs # Legacy implementation (deprecated)
│   │   ├── connection_manager.rs # Smart connection management
│   │   ├── historical.rs    # Historical data gap filling
│   │   └── outbound.rs      # Client WebSocket server
│   ├── math/
│   │   ├── rolling_week.rs  # 7-day rolling calculations
│   │   ├── trades.rs        # Candlestick builder
│   │   └── types.rs         # Data structures
│   ├── storage/
│   │   └── mod.rs           # Disk persistence
│   ├── router.rs            # REST API routes
│   ├── circuit_breaker.rs   # Circuit breaker pattern
│   ├── config.rs            # Configuration management
│   ├── error.rs             # Error types
│   ├── health.rs            # Health monitoring
│   └── metrics.rs           # Prometheus metrics
├── Cargo.toml               # Dependencies
└── README.md               # This file
```

## Performance

- **Memory**: ~100-200MB RAM
- **CPU**: <5% on Raspberry Pi 4
- **Disk**: ~170MB/day of trade data
- **Network**: ~1-2MB/s during active trading

## Development

### Requirements
- Rust 1.70+
- OpenSSL development headers

### Building
```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Clone and build
git clone https://github.com/YOUR_USERNAME/trading-app.git
cd trading-app/backend

# Build with all professional features (default since v0.2.0)
cargo build --release

# The release build includes:
# - Automatic reconnection with gap filling
# - Circuit breakers for failure protection  
# - Health monitoring endpoints
# - Prometheus metrics
# - Smart connection management
```

### Testing
```bash
# Run tests
cargo test

# Check WebSocket connection
wscat -c ws://localhost:3001/ws

# Test API
curl http://localhost:3001/api/status
```

## Deployment

### Systemd Service (Linux/Raspberry Pi)
```ini
[Unit]
Description=Trading Data Collector
After=network.target

[Service]
Type=simple
ExecStart=/path/to/backend/target/release/backend
Restart=always
Environment="RUST_LOG=info"

[Install]
WantedBy=multi-user.target
```

### Docker
```dockerfile
FROM rust:1.70 as builder
WORKDIR /app
COPY . .
RUN cargo build --release

FROM debian:bookworm-slim
COPY --from=builder /app/target/release/backend /usr/local/bin/
CMD ["backend"]
```

## Version History

### v0.2.0 (Current)
- **BREAKING**: Enhanced reconnection is now the default behavior
- All professional features are enabled by default
- Circuit breakers, health monitoring, and metrics included in standard build
- Automatic gap detection and historical data recovery
- Smart connection management with exponential backoff
- Removed need for `--features enhanced_reconnection` flag

### v0.1.0
- Initial release with basic WebSocket connectivity
- Optional enhanced features via feature flag

## Monitoring

Check service health:
```bash
# Service status
systemctl status trade-collector

# View logs
journalctl -u trade-collector -f

# Disk usage
du -sh trade_data/

# API health check
curl http://localhost:3001/api/status
```

## Troubleshooting

### Connection Issues
- Check firewall rules for port 3001
- Verify Binance API is accessible
- Check DNS resolution for stream.binance.com

### High Memory Usage
- Rotate old data files
- Adjust buffer sizes in code
- Enable log rotation

### Data Gaps
- Check systemd logs for crashes
- Verify network stability
- Review reconnection logs

## License

MIT
