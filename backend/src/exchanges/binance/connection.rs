pub use crate::domain::time::current_unix_time;
use futures_util::stream::SplitSink;
use futures_util::SinkExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::RwLock;
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::{
    connect_async, tungstenite::protocol::Message, MaybeTlsStream, WebSocketStream,
};
use tracing::{debug, info, warn};

use crate::error::TradingError;
use crate::exchanges::binance::history::HistoricalDataFetcher;
use crate::storage::StoredTrade;

/// Tracks the state of a WebSocket connection
#[derive(Debug, Clone)]
pub struct ConnectionState {
    /// Last successfully received trade timestamp
    pub last_trade_timestamp: u64,
    /// Connection start time
    pub connected_at: Instant,
    /// Number of reconnection attempts
    pub reconnect_attempts: u32,
    /// Total trades processed in this session
    pub trades_processed: u64,
    /// Whether we're currently filling a gap
    pub filling_gap: bool,
    /// Upper bound of the last successful gap fill window (timestamp ms)
    pub last_gap_fill_end: u64,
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
            connected_at: Instant::now(),
            reconnect_attempts: 0,
            trades_processed: 0,
            filling_gap: false,
            last_gap_fill_end: 0,
        }
    }

    /// Resets the state for a new connection
    pub fn reset_for_reconnect(&mut self) {
        self.connected_at = Instant::now();
        self.trades_processed = 0;
        self.filling_gap = false;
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
        self.connected_at.elapsed().as_secs()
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

    #[tokio::test]
    async fn test_handle_reconnection_after_disconnect() {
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
        manager.update_last_trade(current_unix_time()).await;
        drop(stream);

        let outcome = manager.handle_reconnection().await.unwrap();
        assert!(outcome.gap_trades.is_empty());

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

        let state = manager.get_state().await;
        assert!(!state.filling_gap);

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

        info!(event = "feed.connected", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", "market-data stream connected");
        Ok(ws_stream)
    }

    /// Calculates the reconnection delay based on attempt number
    fn calculate_delay(&self, attempts: u32) -> u64 {
        let delay = (self.config.initial_delay_ms as f64
            * self.config.backoff_factor.powi(attempts as i32)) as u64;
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

        let (effective_from, gap_duration) = {
            let mut state = self.state.write().await;
            if state.filling_gap {
                debug!(symbol = %self.symbol, venue = "binance", market = self.market(), "raw-trade recovery already in progress");
                return Ok(Vec::new());
            }

            let mut effective_from = from_timestamp;
            if state.last_gap_fill_end > 0 && effective_from <= state.last_gap_fill_end {
                effective_from = state.last_gap_fill_end.saturating_add(1);
            }

            if effective_from >= to_timestamp {
                debug!(symbol = %self.symbol, venue = "binance", market = self.market(), "raw-trade recovery already covered");
                return Ok(Vec::new());
            }

            let gap_duration = to_timestamp.saturating_sub(effective_from);
            if gap_duration > self.config.max_backfill_window_ms {
                state.last_gap_fill_end = state.last_gap_fill_end.max(to_timestamp);
                warn!(event = "recovery.gap_unrecoverable", symbol = %self.symbol, venue = "binance", market = self.market(), gap_ms = gap_duration, max_gap_ms = self.config.max_backfill_window_ms, "raw-trade gap exceeds recovery window");
                return Err(TradingError::DataGap(effective_from, to_timestamp));
            }

            state.filling_gap = true;
            (effective_from, gap_duration)
        };

        debug!(event = "recovery.started", symbol = %self.symbol, venue = "binance", market = self.market(), gap_ms = gap_duration, "raw-trade recovery started");

        let result = if gap_duration < 300000 {
            // Less than 5 minutes
            // For small gaps, use recent trades endpoint
            self.historical_fetcher
                .fetch_recent_trades(&self.symbol, 500)
                .await
                .map(|trades| {
                    trades
                        .into_iter()
                        .filter(|t| t.timestamp > effective_from && t.timestamp <= to_timestamp)
                        .collect::<Vec<_>>()
                })
        } else {
            // For larger gaps, use historical range endpoint
            self.historical_fetcher
                .fetch_trades_range(&self.symbol, effective_from, to_timestamp)
                .await
                .map(|trades| {
                    trades
                        .into_iter()
                        .filter(|t| t.timestamp > effective_from && t.timestamp <= to_timestamp)
                        .collect::<Vec<_>>()
                })
        };

        // Clear gap filling flag
        {
            let mut state = self.state.write().await;
            state.filling_gap = false;
            if result.is_ok() {
                state.last_gap_fill_end = state.last_gap_fill_end.max(to_timestamp);
            }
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
            state.reconnect_attempts += 1;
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
        let current_time = current_unix_time();
        let gap = if last_timestamp > 0 {
            current_time.saturating_sub(last_timestamp)
        } else {
            0
        };
        let mut gap_trades = Vec::new();

        if gap >= 1000 && self.historical_fetcher.history_allowed(&self.symbol) {
            // Failures are logged by fill_gap; keep the live socket usable regardless.
            if let Ok(trades) = self.fill_gap(last_timestamp, current_time).await {
                gap_trades = trades;
            }
        }

        // Reset state for new connection
        let mut state = self.state.write().await;
        let previous_uptime = state.uptime_seconds();
        state.reset_for_reconnect();

        // Reset attempt counter if we've been stable for long enough
        if previous_uptime >= self.config.reset_after_seconds {
            state.reconnect_attempts = 0;
            debug!(symbol = %self.symbol, venue = "binance", market = self.market(), uptime_secs = previous_uptime, "reconnect counter reset");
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
    ) -> bool {
        let ping_data = vec![0u8; 8]; // Simple ping payload
        if let Err(e) = write.send(Message::Ping(ping_data.into())).await {
            warn!(event = "feed.heartbeat_failed", symbol = %self.symbol, venue = "binance", market = self.market(), feed = "trades", error = %e, "market-data heartbeat failed");
            return false;
        }
        debug!(symbol = %self.symbol, venue = "binance", market = self.market(), "market-data heartbeat sent");
        true
    }
}
