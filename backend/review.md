# Backend Review (Jane Street-style)

Scope: review focused on backend implementation quality, correctness, reliability, and production readiness. This is intentionally critical and highlights suboptimal implementations that would be flagged in a senior-level trading systems review.

## Critical (correctness / data integrity)
- Global mutable singleton state and implicit fallback defaults hide missing initialization and allow misconfigured production runs. `backend/src/websocket/binance.rs` uses `OnceCell` with silent fallbacks for metrics, storage, and breakers; this makes dependency lifecycles implicit and hard to test or reason about.
- Historical data sources are inconsistent and duplicated. `backend/src/historical.rs` uses `/fapi` while `backend/src/websocket/historical.rs` uses `/api` (spot). `backend/src/websocket/connection_manager.rs` always uses the spot fetcher while `backend/src/websocket/binance.rs` calls the futures fetcher. This mixes data sources for gap filling and reconciliation, producing invalid backfills.
- Storage writes are not durable and data loss is expected on crash. `backend/src/storage/mod.rs` buffers up to tens of thousands of trades and flushes every 30s without fsync; errors are ignored and `add_trade` failures are only logged in callers.
- API endpoints swallow storage errors and still return 200 with empty data. `backend/src/router.rs` uses `unwrap_or_default()` across all reads, masking failures and allowing silent data loss to propagate to clients.
- Rolling buffer invariants are violated by direct mutation. `backend/src/websocket/binance.rs` modifies `RollingWeeklyData.data` directly for open interest updates, bypassing segment trees and relative value recalculation. This corrupts derived metrics and any range-based computations.

## High impact (reliability / performance)
- Blocking file I/O inside async handlers with coarse locking. `backend/src/router.rs` locks the entire `DataStorage` and performs synchronous disk reads, stalling the Tokio runtime under load and preventing concurrent processing.
- No pagination, filtering, or limits in REST handlers. `backend/src/router.rs` loads all trades into memory and returns unbounded datasets, guaranteeing latency spikes and out-of-memory risks on large date ranges.
- WebSocket fanout is unbounded and has no backpressure handling. `backend/src/websocket/outbound.rs` uses `broadcast::Sender<String>` and ignores lag; slow clients will drop messages without visibility. This is not acceptable for market data delivery.
- Gap-filling and reconciliation can spawn unbounded background tasks. `backend/src/websocket/binance.rs` spawns tasks on every detected gap without coordination, cancellation, or rate control.
- Rate limiting and circuit breaking are not applied consistently. `backend/src/websocket/connection_manager.rs` uses a separate fetcher with no shared limiter/breaker, allowing uncontrolled API usage during reconnection storms.
- Hard-coded symbol and endpoints block multi-symbol support and make config misleading. `backend/src/websocket/binance.rs` (PRIMARY_SYMBOL) and open-interest URL hardcode BTCUSDT; config fields for symbols are absent, yet the code appears "configurable."
- Metrics reporting is misleading. `backend/src/metrics.rs` reports load average as "CPU percent" and `backend/src/health.rs` reports buffer/storage sizes as zero, producing false health signals.
- Unsafe lock-free structure is used without measurable benefit. `backend/src/lockfree.rs` adds unsafe complexity while the producer side is serialized via a `Mutex` in `DataStorage`; the optimization is neither necessary nor correctly leveraged.

## Medium (design / maintainability)
- Documentation and comments oversell features not implemented. `backend/src/storage/mod.rs` claims zero-copy rkyv + zstd compression, but stores JSONL and parses line-by-line.
- Duplicate/unused implementations add maintenance risk. `backend/src/websocket/binance_enhanced.rs` and `backend/src/math/trades_enhanced.rs` appear redundant with the active codepath.
- Widespread `unwrap` / `unwrap_or_default` on parsing and options leads to silent data corruption or panics. Examples: `backend/src/websocket/historical.rs`, `backend/src/historical.rs`, `backend/src/math/trades.rs`.
- Config values are unused or ignored. `backend/src/config.rs` defines storage buffer size, flush interval, compression options, and worker thread counts, but core systems use hard-coded constants.
- Data precision is brittle. Converting prices and quantities with fixed scaling (`price * 100`, `qty * 1e8`) and `f64` parsing loses precision for symbols with different tick sizes and risks overflow. See `backend/src/websocket/binance.rs`, `backend/src/historical.rs`, `backend/src/storage/mod.rs`.
- `RollingWeeklyData` exposes internal storage (`data`) publicly, allowing external mutation and invariant violations. This is the root cause for several metric consistency bugs.
- CLI commands in `backend/src/main.rs` create nested Tokio runtimes and block inside async context. This is unnecessary and can deadlock on runtime configuration changes.

## Testing gaps
- No integration tests for WebSocket streaming, backfill/reconciliation, or REST endpoints. The tests are mostly unit-level and do not validate system-level invariants.
- No regression tests for data gap detection or storage durability; critical failure paths are untested.
- No property tests for buffer invariants or segment tree consistency, despite heavy use of custom data structures.

## Security / operational hygiene
- No authentication/authorization for admin or metrics endpoints; all services bind to 0.0.0.0 by default. This is unsafe in any real deployment.
- No TLS or ingress protection on WebSocket or REST endpoints.
