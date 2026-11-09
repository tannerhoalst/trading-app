pub use crate::domain::time::current_unix_time;
use futures_util::stream::SplitSink;
use futures_util::SinkExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock};
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::{
    connect_async, tungstenite::protocol::Message, MaybeTlsStream, WebSocketStream,
};
use tracing::{debug, info, warn};

use crate::error::TradingError;
use crate::exchanges::binance::history::HistoricalDataFetcher;
use crate::storage::StoredTrade;

#[derive(Debug, Clone)]
enum ConnectionPhase {
    Disconnected,
    Connected { since: Instant },
}

/// Successfully fetched interval, with an exclusive lower and inclusive upper bound.
#[derive(Debug, Clone, Copy)]
struct RecoveryWindow {
    from: u64,
    to: u64,
}

/// Tracks the state of a WebSocket connection
#[derive(Debug, Clone)]
pub struct ConnectionState {
    /// Last successfully received trade timestamp
    pub last_trade_timestamp: u64,
    phase: ConnectionPhase,
    /// Number of reconnection attempts
    pub reconnect_attempts: u32,
    /// Total trades processed in this session
    pub trades_processed: u64,
}

impl Default for ConnectionState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectionState {
    pub fn new() -> Self {
        Self {
            last_trade_timestamp: 0,
            phase: ConnectionPhase::Disconnected,
            reconnect_attempts: 0,
            trades_processed: 0,
        }
    }

    fn connected(&mut self) {
        self.phase = ConnectionPhase::Connected {
            since: Instant::now(),
        };
        self.trades_processed = 0;
    }

    fn begin_reconnect(&mut self, reset_after_seconds: u64) {
        let previous = std::mem::replace(&mut self.phase, ConnectionPhase::Disconnected);
        if let ConnectionPhase::Connected { since } = previous {
            if since.elapsed().as_secs() >= reset_after_seconds {
                self.reconnect_attempts = 0;
            }
        }
        self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
    }

    /// Updates the last trade timestamp
    pub fn update_last_trade(&mut self, timestamp: u64) {
        if timestamp > self.last_trade_timestamp {
            self.last_trade_timestamp = timestamp;
        }
        self.trades_processed += 1;
    }

    /// Calculates connection uptime in seconds
    pub fn uptime_seconds(&self) -> u64 {
        match self.phase {
            ConnectionPhase::Connected { since } => since.elapsed().as_secs(),
            ConnectionPhase::Disconnected => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit_breaker::CircuitBreaker;
    use crate::error::TradingError;
    use crate::exchanges::binance::history::MarketKind;
    use crate::metrics::MetricsCollector;
    use axum::http::StatusCode;
    use axum::{routing::get, Router};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    fn test_manager(base_url: String, config: ReconnectionConfig) -> ConnectionManager {
        ConnectionManager::with_config(
            "ws://unused",
            "TEST",
            "BTCUSDT",
            Arc::new(HistoricalDataFetcher::new(
                MarketKind::Spot,
                Arc::new(CircuitBreaker::new("test")),
                Arc::new(MetricsCollector::new()),
                base_url,
            )),
            config,
        )
    }

    #[test]
    fn reconnect_backoff_counts_only_connected_time() {
        let mut state = ConnectionState::new();
        assert_eq!(state.uptime_seconds(), 0);
        state.reconnect_attempts = 5;
        state.begin_reconnect(0); // Even a zero threshold cannot treat disconnected as stable.
        assert_eq!(state.reconnect_attempts, 6);
        state.connected();
        state.begin_reconnect(300); // An unstable socket preserves backoff.
        assert_eq!(state.reconnect_attempts, 7);
        state.phase = ConnectionPhase::Connected {
            since: Instant::now() - Duration::from_secs(301),
        };
        state.begin_reconnect(300);
        assert_eq!(state.reconnect_attempts, 1);
        state.begin_reconnect(0); // A failed reconnect does not reset it again.
        assert_eq!(state.reconnect_attempts, 2);
    }

    #[tokio::test]
    async fn cancelled_recovery_releases_ownership_without_committing_coverage() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let requests = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new(tokio::sync::Notify::new());
        let handler_requests = requests.clone();
        let handler_entered = entered.clone();
        let app = Router::new().route(
            "/api/v3/aggTrades",
            get(move || {
                let requests = handler_requests.clone();
                let entered = handler_entered.clone();
                async move {
                    if requests.fetch_add(1, Ordering::SeqCst) == 0 {
                        entered.notify_one();
                        std::future::pending::<()>().await;
                    }
                    axum::Json(serde_json::json!([]))
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let manager = Arc::new(test_manager(
            format!("http://{}", listener.local_addr().unwrap()),
            ReconnectionConfig::default(),
        ));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let fetching = manager.clone();
        let task = tokio::spawn(async move { fetching.fill_gap(1000, 2000).await });
        timeout(Duration::from_secs(5), entered.notified())
            .await
            .unwrap();
        assert!(manager.recovery.try_lock().is_err());
        assert!(manager.fill_gap(1000, 2000).await.unwrap().is_empty());
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(manager.recovery.try_lock().unwrap().is_none());
        manager.fill_gap(1000, 2000).await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert_eq!(manager.recovery.lock().await.unwrap().to, 2000);
        server.abort();
    }

    #[tokio::test]
    async fn recovery_commits_only_fetched_intervals_and_preserves_boundaries() {
        use std::collections::HashMap;
        let queries = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = queries.clone();
        let app = Router::new().route(
            "/api/v3/aggTrades",
            get(
                move |axum::extract::Query(query): axum::extract::Query<
                    HashMap<String, String>,
                >| {
                    let recorded = recorded.clone();
                    async move {
                        let start: u64 = query["startTime"].parse().unwrap();
                        let end: u64 = query["endTime"].parse().unwrap();
                        recorded.lock().unwrap().push((start, end));
                        axum::Json([1500, 2000, 2001, 2500].into_iter()
                    .filter(|t| *t >= start && *t <= end)
                    .map(|t| serde_json::json!({"a":t, "p":"100", "q":"1", "T":t, "m":false}))
                    .collect::<Vec<_>>())
                    }
                },
            ),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let manager = test_manager(
            format!("http://{}", listener.local_addr().unwrap()),
            ReconnectionConfig {
                max_backfill_window_ms: 2000,
                ..ReconnectionConfig::default()
            },
        );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        assert!(matches!(
            manager.fill_gap(0, 3000).await,
            Err(TradingError::DataGap(..))
        ));
        assert!(manager.recovery.try_lock().unwrap().is_none());
        let first = manager.fill_gap(1000, 2000).await.unwrap();
        assert_eq!(
            first.iter().map(|t| t.timestamp).collect::<Vec<_>>(),
            vec![1500, 2000]
        );
        let second = manager.fill_gap(1500, 2500).await.unwrap();
        assert_eq!(
            second.iter().map(|t| t.timestamp).collect::<Vec<_>>(),
            vec![2001, 2500]
        );
        assert!(manager.fill_gap(1000, 2500).await.unwrap().is_empty()); // Already covered.
        manager.fill_gap(500, 900).await.unwrap(); // Earlier gaps must still be fetched.
        assert_eq!(
            *queries.lock().unwrap(),
            vec![(1001, 2000), (2001, 2500), (501, 900)]
        );
        assert_eq!(manager.calculate_delay(1), manager.config.initial_delay_ms);
        assert_eq!(
            manager.calculate_delay(u32::MAX),
            manager.config.max_delay_ms
        );
        server.abort();
    }

    #[tokio::test]
    async fn reconnect_returns_live_socket_despite_unrecoverable_fourteen_hour_gap() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = accept_async(stream).await.unwrap();
                sleep(Duration::from_millis(25)).await;
                let _ = ws.close(None).await;
            }
        });

        let breaker = Arc::new(CircuitBreaker::new("test"));
        let metrics = Arc::new(MetricsCollector::new());
        let fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            breaker,
            metrics,
            "http://127.0.0.1:1".to_string(),
        ));

        let config = ReconnectionConfig {
            initial_delay_ms: 0,
            max_delay_ms: 1,
            backoff_factor: 1.0,
            reset_after_seconds: 0,
            connection_timeout_seconds: 2,
            ping_interval_seconds: 1,
            pong_timeout_seconds: 1,
            max_backfill_window_ms: 10000,
        };

        let manager = ConnectionManager::with_config(
            format!("ws://{}", addr),
            "TEST",
            "BTCUSDT",
            fetcher,
            config,
        );

        let stream = manager.connect().await.unwrap();
        let before_outage = current_unix_time() - 14 * 3600 * 1000;
        manager.update_last_trade(before_outage).await;
        drop(stream);

        let outcome = manager.handle_reconnection().await.unwrap();
        assert!(outcome.gap_trades.is_empty());
        assert!(
            manager.recovery.lock().await.is_none(),
            "unfetched gap claimed as recovered"
        );
        assert_eq!(
            manager.get_state().await.last_trade_timestamp,
            before_outage
        );

        let _ = server.await;
    }

    #[tokio::test]
    async fn test_fill_gap_rate_limit_resets_state() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let app = Router::new().route(
            "/api/v3/aggTrades",
            get(|| async { StatusCode::TOO_MANY_REQUESTS }),
        );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let breaker = Arc::new(CircuitBreaker::new("test"));
        let metrics = Arc::new(MetricsCollector::new());
        let fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            breaker,
            metrics,
            format!("http://{}", addr),
        ));

        let manager = ConnectionManager::with_config(
            format!("ws://{}", addr),
            "TEST",
            "BTCUSDT",
            fetcher,
            ReconnectionConfig::default(),
        );

        let result = manager.fill_gap(1000, 2000).await;
        let err = result.expect_err("expected rate limit error");
        assert!(matches!(err, TradingError::RateLimitExceeded(_)));

        let recovery = manager
            .recovery
            .try_lock()
            .expect("failed request released recovery");
        assert!(recovery.is_none());

        server.abort();
    }
}

/// Configuration for reconnection behavior
#[derive(Debug, Clone)]
pub struct ReconnectionConfig {
    /// Initial delay before first reconnection attempt (ms)
    pub initial_delay_ms: u64,
    /// Maximum delay between reconnection attempts (ms)
    pub max_delay_ms: u64,
    /// Factor by which to multiply delay on each attempt
    pub backoff_factor: f64,
    /// Reset attempt counter after this many seconds of stable connection
    pub reset_after_seconds: u64,
    /// Maximum time to wait for a connection to establish (seconds)
    pub connection_timeout_seconds: u64,
    /// Interval for sending ping messages (seconds)
    pub ping_interval_seconds: u64,
    /// Timeout for receiving pong response (seconds)
    pub pong_timeout_seconds: u64,
    /// Maximum gap fill window (ms) before refusing backfill
    pub max_backfill_window_ms: u64,
}

impl Default for ReconnectionConfig {
    fn default() -> Self {
        Self {
            initial_delay_ms: 1000,
            max_delay_ms: 60000,
            backoff_factor: 2.0,
            reset_after_seconds: 300, // 5 minutes
            connection_timeout_seconds: 30,
            ping_interval_seconds: 30,
            pong_timeout_seconds: 10,
            max_backfill_window_ms: 3600000, // 1 hour
        }
    }
}

/// Manages WebSocket connections with automatic reconnection and data continuity
pub struct ConnectionManager {
    /// WebSocket URL
    url: String,
    /// Connection state
    state: Arc<RwLock<ConnectionState>>,
    /// The scoped lock owns recovery; dropping a cancelled fetch releases it automatically.
    recovery: Mutex<Option<RecoveryWindow>>,
    /// Reconnection configuration
    config: ReconnectionConfig,
    /// Historical data fetcher
    historical_fetcher: Arc<HistoricalDataFetcher>,
    /// Symbol for historical queries
    symbol: String,
    /// Name for logging
    name: String,
}

/// Result of a reconnection attempt, including a fresh stream and any gap data.
pub struct ReconnectionOutcome {
    /// Newly established WebSocket stream ready for consumption
    pub stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// Historical trades fetched to fill gaps before resuming live data
    pub gap_trades: Vec<StoredTrade>,
}

impl ConnectionManager {
    /// Creates a new connection manager with custom configuration
    pub fn with_config(
        url: impl Into<String>,
        name: impl Into<String>,
        symbol: impl Into<String>,
        historical_fetcher: Arc<HistoricalDataFetcher>,
        config: ReconnectionConfig,
    ) -> Self {
        Self {
            url: url.into(),
            state: Arc::new(RwLock::new(ConnectionState::new())),
            recovery: Mutex::new(None),
            config,
            historical_fetcher,
            symbol: symbol.into(),
            name: name.into(),
        }
    }

    fn market(&self) -> &str {
        match self.name.as_str() {
            "SPOT" => "spot",
            "FUTURES" => "perpetual",
            name => name,
        }
    }

    /// Establishes a WebSocket connection with timeout
    pub async fn connect(
        &self,
    ) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, TradingError> {
        debug!(event = "feed.connecting", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", "market-data stream connecting");

        let connect_future = connect_async(&self.url);
        let (ws_stream, _) = timeout(
            Duration::from_secs(self.config.connection_timeout_seconds),
            connect_future,
        )
        .await
        .map_err(|_| {
            TradingError::WebSocketError(format!(
                "Connection timeout after {} seconds",
                self.config.connection_timeout_seconds
            ))
        })?
        .map_err(|e| TradingError::WebSocketError(format!("Connection failed: {}", e)))?;

        self.state.write().await.connected();
        info!(event = "feed.connected", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", "market-data stream connected");
        Ok(ws_stream)
    }

    /// Calculates the reconnection delay based on attempt number
    fn calculate_delay(&self, attempts: u32) -> u64 {
        let delay = (self.config.initial_delay_ms as f64
            * self
                .config
                .backoff_factor
                .powf(f64::from(attempts.saturating_sub(1)))) as u64;
        delay.min(self.config.max_delay_ms)
    }

    /// Fills data gap using historical API
    pub async fn fill_gap(
        &self,
        from_timestamp: u64,
        to_timestamp: u64,
    ) -> Result<Vec<StoredTrade>, TradingError> {
        if from_timestamp >= to_timestamp || !self.historical_fetcher.history_allowed(&self.symbol)
        {
            return Ok(Vec::new());
        }

        let Ok(mut recovery) = self.recovery.try_lock() else {
            debug!(symbol = %self.symbol, venue = "binance", market = self.market(), "raw-trade recovery already in progress");
            return Ok(Vec::new());
        };
        // A later completed interval must not hide an earlier, still-missing gap.
        let previous =
            recovery.filter(|window| from_timestamp >= window.from && from_timestamp <= window.to);
        let effective_from = previous.map_or(from_timestamp, |window| window.to);
        if effective_from >= to_timestamp {
            return Ok(Vec::new());
        }
        let gap_duration = to_timestamp - effective_from;
        if gap_duration > self.config.max_backfill_window_ms {
            warn!(event = "recovery.gap_unrecoverable", symbol = %self.symbol, venue = "binance", market = self.market(), gap_ms = gap_duration, max_gap_ms = self.config.max_backfill_window_ms, "raw-trade gap exceeds recovery window");
            return Err(TradingError::DataGap(effective_from, to_timestamp));
        }

        debug!(event = "recovery.started", symbol = %self.symbol, venue = "binance", market = self.market(), gap_ms = gap_duration, "raw-trade recovery started");
        // Even a short busy-market gap can exceed 500 trades. Only a paginated range can
        // establish coverage. The fetcher accepts inclusive bounds; our lower bound is exclusive.
        let result = self
            .historical_fetcher
            .fetch_trades_range(&self.symbol, effective_from + 1, to_timestamp)
            .await;
        if result.is_ok() {
            *recovery = Some(RecoveryWindow {
                from: previous.map_or(from_timestamp, |window| window.from),
                to: to_timestamp,
            });
        }

        match &result {
            Ok(trades) => {
                debug!(event = "recovery.fetched", symbol = %self.symbol, venue = "binance", market = self.market(), trades = trades.len(), "raw trades fetched")
            }
            Err(TradingError::HistoryNotSelected(_)) => {
                debug!(symbol = %self.symbol, "raw-trade recovery paused: chart not selected")
            }
            Err(e) => {
                warn!(event = "recovery.failed", symbol = %self.symbol, venue = "binance", market = self.market(), error = %e, "raw-trade recovery failed")
            }
        }

        result
    }

    /// Handles reconnection after disconnect
    pub async fn handle_reconnection(&self) -> Result<ReconnectionOutcome, TradingError> {
        // Increment attempt counter and capture state needed for logging/gap detection
        let (delay, last_timestamp, attempts) = {
            let mut state = self.state.write().await;
            state.begin_reconnect(self.config.reset_after_seconds);
            let delay = self.calculate_delay(state.reconnect_attempts);
            let attempts = state.reconnect_attempts;
            (delay, state.last_trade_timestamp, attempts)
        };

        warn!(event = "feed.reconnecting", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", attempt = attempts, retry_ms = delay, "market-data stream reconnecting");

        // Wait before reconnecting
        sleep(Duration::from_millis(delay)).await;

        // Attempt to reconnect
        let ws_stream = self.connect().await?;

        // Check for data gap
        let current_time_ms = current_unix_time();
        let gap = if last_timestamp > 0 {
            current_time_ms.saturating_sub(last_timestamp)
        } else {
            0
        };
        let mut gap_trades = Vec::new();

        if gap >= 1000 && self.historical_fetcher.history_allowed(&self.symbol) {
            // Failures are logged by fill_gap; keep the live socket usable regardless.
            if let Ok(trades) = self.fill_gap(last_timestamp, current_time_ms).await {
                gap_trades = trades;
            }
        }

        Ok(ReconnectionOutcome {
            stream: ws_stream,
            gap_trades,
        })
    }

    /// Interval (seconds) between ping health checks.
    pub fn ping_interval_secs(&self) -> u64 {
        self.config.ping_interval_seconds
    }

    /// Maximum allowed delay (seconds) without a pong response.
    pub fn pong_timeout_secs(&self) -> u64 {
        self.config.pong_timeout_seconds
    }

    /// Gets the current connection state
    pub async fn get_state(&self) -> ConnectionState {
        self.state.read().await.clone()
    }

    /// Updates the last trade timestamp
    pub async fn update_last_trade(&self, timestamp: u64) {
        let mut state = self.state.write().await;
        state.update_last_trade(timestamp);
    }

    /// Sends a ping to verify the connection is still writable.
    pub async fn monitor_health(
        &self,
        write: &mut SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>,
        payload: [u8; 8],
    ) -> bool {
        let result = timeout(
            Duration::from_secs(self.config.connection_timeout_seconds.max(1)),
            write.send(Message::Ping(payload.to_vec().into())),
        )
        .await;
        if !matches!(result, Ok(Ok(()))) {
            warn!(event = "feed.heartbeat_failed", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", error = ?result, "market-data heartbeat failed");
            return false;
        }
        debug!(symbol = %self.symbol, venue = "binance", market = self.market(), "market-data heartbeat sent");
        true
    }
}
