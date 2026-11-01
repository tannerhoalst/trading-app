use crate::circuit_breaker::CircuitBreaker;
use crate::error::{Result, TradingError};
use crate::metrics::{MetricsCollector, PerfTimer};
use crate::storage::StoredTrade;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REQUEST_ATTEMPTS: usize = 3;
const INITIAL_RETRY_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy)]
pub enum MarketKind {
    Spot,
    Futures,
}

impl MarketKind {
    fn agg_trades_path(self) -> &'static str {
        match self {
            Self::Spot => "/api/v3/aggTrades",
            Self::Futures => "/fapi/v1/aggTrades",
        }
    }

    fn pagination_delay(self) -> Duration {
        match self {
            Self::Spot => Duration::from_millis(60),
            // USD-M aggregate-trade requests carry substantial request weight. Keep the profile
            // bootstrap below the shared-IP minute budget used by live REST polling.
            Self::Futures => Duration::from_millis(550),
        }
    }
}

/// Binance historical trade response
#[derive(Debug, Deserialize)]
struct BinanceHistoricalTrade {
    #[serde(rename = "a")]
    aggregate_id: u64,
    #[serde(rename = "p")]
    price: String,
    #[serde(rename = "q")]
    quantity: String,
    #[serde(rename = "T")]
    timestamp: u64,
    #[serde(rename = "m")]
    is_buyer_maker: bool,
}

/// Historical data fetcher with circuit breaker protection
pub struct HistoricalDataFetcher {
    history_scheduler: OnceLock<crate::history::scheduler::HistoryScheduler>,
    circuit_breaker: Arc<CircuitBreaker>,
    metrics: Arc<MetricsCollector>,
    client: reqwest::Client,
    api_base_url: String,
    market: MarketKind,
}

impl HistoricalDataFetcher {
    pub fn new(
        market: MarketKind,
        circuit_breaker: Arc<CircuitBreaker>,
        metrics: Arc<MetricsCollector>,
        api_base_url: String,
    ) -> Self {
        Self::with_request_timeout(
            market,
            circuit_breaker,
            metrics,
            api_base_url,
            DEFAULT_REQUEST_TIMEOUT,
        )
    }

    pub fn with_request_timeout(
        market: MarketKind,
        circuit_breaker: Arc<CircuitBreaker>,
        metrics: Arc<MetricsCollector>,
        api_base_url: String,
        request_timeout: Duration,
    ) -> Self {
        let client = reqwest::Client::builder()
            .timeout(request_timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "failed to configure Binance HTTP client; using defaults");
                reqwest::Client::new()
            });
        Self {
            history_scheduler: OnceLock::new(),
            circuit_breaker,
            metrics,
            client,
            api_base_url,
            market,
        }
    }

    pub(crate) fn restrict_history_to(
        &self,
        scheduler: crate::history::scheduler::HistoryScheduler,
    ) {
        assert!(
            self.history_scheduler.set(scheduler).is_ok(),
            "history policy already configured"
        );
    }

    pub(crate) fn history_allowed(&self, symbol: &str) -> bool {
        self.history_scheduler.get().is_none_or(|scheduler| {
            crate::domain::Instrument::from_symbol(symbol)
                .is_some_and(|market| scheduler.is_selected(market))
        })
    }

    pub(crate) fn require_history_selection(&self, symbol: &str) -> Result<()> {
        if self.history_allowed(symbol) {
            Ok(())
        } else {
            Err(TradingError::HistoryNotSelected(symbol.to_owned()))
        }
    }

    #[must_use]
    pub fn api_base_url(&self) -> &str {
        &self.api_base_url
    }

    #[must_use]
    pub(crate) fn http_client(&self) -> &reqwest::Client {
        &self.client
    }

    async fn wait_for_request_slot(&self) {
        static SPOT: tokio::sync::Mutex<Option<tokio::time::Instant>> =
            tokio::sync::Mutex::const_new(None);
        static FUTURES: tokio::sync::Mutex<Option<tokio::time::Instant>> =
            tokio::sync::Mutex::const_new(None);
        let (gate, delay) = match self.market {
            MarketKind::Spot => (&SPOT, Duration::from_millis(75)),
            MarketKind::Futures => (&FUTURES, Duration::from_millis(650)),
        };
        let mut last = gate.lock().await;
        if let Some(previous) = *last {
            tokio::time::sleep_until(previous + delay).await;
        }
        *last = Some(tokio::time::Instant::now());
    }

    /// Fetch historical trades for a given time range
    pub async fn fetch_historical_trades(
        &self,
        symbol: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<StoredTrade>> {
        let timer = PerfTimer::new("fetch_historical_trades");

        let mut all_trades = Vec::new();
        let mut window_start = start_time;

        // Binance permits at most a one-hour time range. Aggregate-ID pagination avoids dropping
        // trades when more than 1,000 aggregates share the final millisecond in a page.
        while window_start <= end_time {
            let window_end = window_start.saturating_add(3_600_000 - 1).min(end_time);
            let mut batch = self
                .circuit_breaker
                .call(|| async {
                    self.fetch_trades_batch(symbol, window_start, window_end)
                        .await
                })
                .await?;

            loop {
                if batch.is_empty() {
                    break;
                }

                let batch_len = batch.len();
                let last_id = batch.last().map(|trade| trade.aggregate_id);
                let mut crossed_window_end = false;
                for trade in batch {
                    if trade.timestamp > window_end {
                        crossed_window_end = true;
                        break;
                    }
                    if trade.timestamp < window_start {
                        continue;
                    }
                    if let Some(stored) = Self::to_stored_trade(symbol, trade) {
                        all_trades.push(stored);
                    }
                }

                if crossed_window_end || batch_len < 1000 {
                    break;
                }
                let Some(next_id) = last_id.and_then(|id| id.checked_add(1)) else {
                    break;
                };

                tokio::time::sleep(self.market.pagination_delay()).await;
                batch = self
                    .circuit_breaker
                    .call(|| async { self.fetch_trades_from_id(symbol, next_id).await })
                    .await?;
            }

            let Some(next_window) = window_end.checked_add(1) else {
                break;
            };
            window_start = next_window;
        }

        timer.record_histogram("historical_fetch_duration");
        Ok(all_trades)
    }

    fn to_stored_trade(symbol: &str, trade: BinanceHistoricalTrade) -> Option<StoredTrade> {
        let price = trade.price.parse::<f64>().ok()?;
        let quantity = trade.quantity.parse::<f64>().ok()?;
        if !price.is_finite() || !quantity.is_finite() || price <= 0.0 || quantity <= 0.0 {
            return None;
        }
        let scale = crate::domain::Instrument::from_symbol(symbol)?.price_scale();
        Some(StoredTrade::new(
            (price * scale).round() as u64,
            (quantity * 100_000_000.0) as u64,
            trade.is_buyer_maker,
            trade.timestamp,
        ))
    }

    /// Fetch a range of trades (alias for fetch_historical_trades)
    pub async fn fetch_trades_range(
        &self,
        symbol: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<StoredTrade>> {
        self.fetch_historical_trades(symbol, start_time, end_time)
            .await
    }

    /// Fetch recent trades up to a limit (useful for short gaps)
    pub async fn fetch_recent_trades(&self, symbol: &str, limit: u16) -> Result<Vec<StoredTrade>> {
        let timer = PerfTimer::new("fetch_recent_trades");

        let url = format!(
            "{}{}?symbol={}&limit={}",
            self.api_base_url.trim_end_matches('/'),
            self.market.agg_trades_path(),
            symbol,
            limit
        );

        let binance_trades = self.fetch_trades_url(symbol, &url).await?;

        let mut trades = Vec::with_capacity(binance_trades.len());
        for trade in binance_trades {
            if let Some(trade) = Self::to_stored_trade(symbol, trade) {
                trades.push(trade);
            }
        }

        timer.record_histogram("historical_fetch_duration");
        Ok(trades)
    }

    /// Fetch a batch of trades from Binance API
    async fn fetch_trades_batch(
        &self,
        symbol: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<BinanceHistoricalTrade>> {
        let url = format!(
            "{}{}?symbol={}&startTime={}&endTime={}&limit=1000",
            self.api_base_url.trim_end_matches('/'),
            self.market.agg_trades_path(),
            symbol,
            start_time,
            end_time
        );

        let binance_trades = self.fetch_trades_url(symbol, &url).await?;

        tracing::debug!(
            "Fetched {} historical trades from {} to {}",
            binance_trades.len(),
            DateTime::<Utc>::from_timestamp_millis(start_time as i64)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "invalid".to_string()),
            DateTime::<Utc>::from_timestamp_millis(end_time as i64)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "invalid".to_string())
        );

        Ok(binance_trades)
    }

    async fn fetch_trades_from_id(
        &self,
        symbol: &str,
        from_id: u64,
    ) -> Result<Vec<BinanceHistoricalTrade>> {
        let url = format!(
            "{}{}?symbol={}&fromId={}&limit=1000",
            self.api_base_url.trim_end_matches('/'),
            self.market.agg_trades_path(),
            symbol,
            from_id
        );
        self.fetch_trades_url(symbol, &url).await
    }

    async fn fetch_trades_url(
        &self,
        symbol: &str,
        url: &str,
    ) -> Result<Vec<BinanceHistoricalTrade>> {
        let mut retry_delay = INITIAL_RETRY_DELAY;
        for attempt in 1..=MAX_REQUEST_ATTEMPTS {
            self.require_history_selection(symbol)?;
            self.wait_for_request_slot().await;
            let start = std::time::Instant::now();
            self.require_history_selection(symbol)?;
            let response = match self.client.get(url).send().await {
                Ok(response) => response,
                Err(error)
                    if attempt < MAX_REQUEST_ATTEMPTS
                        && (error.is_timeout() || error.is_connect()) =>
                {
                    tracing::debug!(
                        attempt,
                        max_attempts = MAX_REQUEST_ATTEMPTS,
                        retry_delay_ms = retry_delay.as_millis(),
                        %error,
                        "transient Binance aggregate-trade request failure; retrying"
                    );
                    tokio::time::sleep(retry_delay).await;
                    retry_delay = retry_delay.saturating_mul(2);
                    continue;
                }
                Err(error) => {
                    return Err(TradingError::ApiError(format!("Request failed: {error}")));
                }
            };
            let status = response.status();
            self.metrics.record_api_request(
                self.market.agg_trades_path(),
                "GET",
                start.elapsed().as_millis() as f64,
                status.as_u16(),
            );
            if status.as_u16() == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance aggregate-trade rate limit exceeded".to_string(),
                ));
            }
            if status.is_server_error() && attempt < MAX_REQUEST_ATTEMPTS {
                tracing::debug!(
                    attempt,
                    max_attempts = MAX_REQUEST_ATTEMPTS,
                    retry_delay_ms = retry_delay.as_millis(),
                    %status,
                    "transient Binance aggregate-trade response; retrying"
                );
                tokio::time::sleep(retry_delay).await;
                retry_delay = retry_delay.saturating_mul(2);
                continue;
            }
            if !status.is_success() {
                return Err(TradingError::ApiError(format!(
                    "Failed to fetch historical data from Binance: {status}"
                )));
            }
            return response.json().await.map_err(|error| {
                TradingError::ApiError(format!("Invalid Binance response: {error}"))
            });
        }
        unreachable!("request retry loop always returns on its final attempt")
    }

    /// Fill data gap with historical trades
    pub async fn fill_gap(
        &self,
        symbol: &str,
        gap_start: u64,
        gap_end: u64,
    ) -> Result<Vec<StoredTrade>> {
        if gap_end < gap_start {
            return Ok(Vec::new());
        }
        // Missing trade IDs can share a millisecond; duration alone cannot exclude a gap.
        let gap_duration_ms = gap_end - gap_start;

        if gap_duration_ms > 3600000 {
            // Gap larger than 1 hour - log as data gap
            return Err(TradingError::DataGap(gap_start, gap_end));
        }

        tracing::debug!(
            event = "recovery.started",
            symbol,
            venue = "binance",
            gap_ms = gap_duration_ms,
            from_ms = gap_start,
            to_ms = gap_end,
            "raw-trade recovery started"
        );

        // Fetch historical data to fill the gap
        self.fetch_historical_trades(symbol, gap_start, gap_end)
            .await
    }

    /// Backfill historical data for a given number of hours
    pub async fn backfill(&self, symbol: &str, hours: u64) -> Result<Vec<StoredTrade>> {
        let now = Utc::now().timestamp_millis() as u64;
        let start = now - (hours * 3600 * 1000);

        let mut all_trades = Vec::new();
        let mut current_start = start;

        // Fetch in 1-hour batches to avoid hitting limits
        while current_start < now {
            let current_end = (current_start + 3600000).min(now);

            match self
                .fetch_historical_trades(symbol, current_start, current_end)
                .await
            {
                Ok(trades) => {
                    all_trades.extend(trades);
                }
                Err(e @ TradingError::HistoryNotSelected(_)) => return Err(e),
                Err(e) => {
                    tracing::warn!(
                        event = "recovery.failed", symbol, venue = "binance", from_ms = current_start, to_ms = current_end, error = %e, "raw-trade batch failed"
                    );

                    // If we hit rate limit, wait and retry
                    if matches!(e, TradingError::RateLimitExceeded(_)) {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        continue;
                    }

                    // For other errors, skip this batch
                }
            }

            current_start = current_end;

            // Small delay between batches to avoid rate limiting
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        tracing::info!(
            event = "recovery.fetched",
            symbol,
            venue = "binance",
            trades = all_trades.len(),
            hours,
            "raw-trade recovery fetched"
        );

        Ok(all_trades)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_request(stream: &mut tokio::net::TcpStream) {
        let mut request = Vec::new();
        let mut buffer = [0_u8; 512];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).await.unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
        }
    }

    #[tokio::test]
    async fn raw_history_only_requests_the_selected_market() {
        use crate::domain::Instrument::{Bitcoin, Ethena};
        use crate::history::scheduler::HistoryScheduler;
        for market in [MarketKind::Spot, MarketKind::Futures] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let scheduler = HistoryScheduler::new();
            let breaker = Arc::new(CircuitBreaker::new("selection-test"));
            let fetcher = HistoricalDataFetcher::new(
                market,
                breaker.clone(),
                Arc::new(MetricsCollector::new()),
                format!("http://{address}"),
            );
            fetcher.restrict_history_to(scheduler.clone());
            assert!(matches!(
                fetcher.fetch_historical_trades("ENAUSDT", 1000, 2000).await,
                Err(TradingError::HistoryNotSelected(_))
            ));
            let btc = scheduler.select(Bitcoin);
            assert!(matches!(
                fetcher.fetch_historical_trades("ENAUSDT", 1000, 2000).await,
                Err(TradingError::HistoryNotSelected(_))
            ));
            assert!(
                tokio::time::timeout(Duration::from_millis(20), listener.accept())
                    .await
                    .is_err()
            );
            let ena = scheduler.select(Ethena);
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                read_request(&mut stream).await;
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]").await.unwrap();
            });
            assert!(fetcher
                .fetch_historical_trades("ENAUSDT", 1000, 2000)
                .await
                .unwrap()
                .is_empty());
            server.await.unwrap();
            drop(ena);
            assert!(!fetcher.history_allowed("ENAUSDT"));
            assert!(fetcher.history_allowed("BTCUSDT"));
            drop(btc);
            assert!(!fetcher.history_allowed("BTCUSDT"));
            assert_eq!(breaker.metrics().failed_requests, 0);
        }
    }

    #[tokio::test]
    async fn changing_charts_stops_raw_history_pagination_and_retries() {
        use crate::domain::Instrument::{Bitcoin, Ethena};
        use crate::history::scheduler::HistoryScheduler;
        for retry in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let scheduler = HistoryScheduler::new();
            let _btc = scheduler.select(Bitcoin);
            let breaker = Arc::new(CircuitBreaker::new("selection-test"));
            let fetcher = HistoricalDataFetcher::new(
                MarketKind::Spot,
                breaker.clone(),
                Arc::new(MetricsCollector::new()),
                format!("http://{address}"),
            );
            fetcher.restrict_history_to(scheduler.clone());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                read_request(&mut stream).await;
                let ena = scheduler.select(Ethena);
                let body = if retry {
                    String::new()
                } else {
                    serde_json::to_string(&(0..1000).map(|id|
                        serde_json::json!({"a":id,"p":"100","q":"1","T":1000,"m":false})
                    ).collect::<Vec<_>>()).unwrap()
                };
                let status = if retry {
                    "503 Service Unavailable"
                } else {
                    "200 OK"
                };
                let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                stream.write_all(response.as_bytes()).await.unwrap();
                (ena, listener)
            });
            assert!(matches!(
                fetcher.fetch_historical_trades("BTCUSDT", 1000, 2000).await,
                Err(TradingError::HistoryNotSelected(_))
            ));
            let (_ena, listener) = server.await.unwrap();
            assert!(
                tokio::time::timeout(Duration::from_millis(20), listener.accept())
                    .await
                    .is_err()
            );
            assert_eq!(breaker.metrics().failed_requests, 0);
        }
    }

    #[test]
    fn ethena_raw_history_preserves_sub_cent_prices() {
        let trade = serde_json::from_value(
            serde_json::json!({"a":1,"p":"0.18735","q":"12.5","T":1234,"m":false}),
        )
        .unwrap();
        let stored = HistoricalDataFetcher::to_stored_trade("ENAUSDT", trade).unwrap();
        assert_eq!(stored.price, 18735);
        assert_eq!(
            stored.price as f64 / crate::domain::Instrument::Ethena.price_scale(),
            0.18735
        );
    }
    #[tokio::test]
    async fn gap_recovery_fetches_missing_trades_even_in_the_same_millisecond() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            read_request(&mut stream).await;
            let body = r#"[{"a":1,"p":"0.18735","q":"12","T":1000,"m":false}]"#;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            stream.write_all(response.as_bytes()).await.unwrap();
        });
        let fetcher = HistoricalDataFetcher::new(
            MarketKind::Spot,
            Arc::new(CircuitBreaker::new("test")),
            Arc::new(MetricsCollector::new()),
            format!("http://{address}"),
        );
        let trades = fetcher.fill_gap("ENAUSDT", 1000, 1000).await.unwrap();
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].price, 18735);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_gap_detection() {
        let cb = Arc::new(CircuitBreaker::new("test"));
        let metrics = Arc::new(MetricsCollector::new());
        let fetcher = HistoricalDataFetcher::new(
            MarketKind::Futures,
            cb,
            metrics,
            "https://fapi.binance.com".to_string(),
        );

        // Reversed ranges should return empty without an HTTP request.
        let result = fetcher.fill_gap("BTCUSDT", 3000, 1000).await;
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty());

        // Large gap should return error
        let result = fetcher.fill_gap("BTCUSDT", 1000, 3700000).await;
        assert!(matches!(result, Err(TradingError::DataGap(_, _))));
    }

    #[tokio::test]
    async fn retries_transient_server_errors_without_restarting_the_fetch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            read_request(&mut first).await;
            first
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();

            let (mut second, _) = listener.accept().await.unwrap();
            read_request(&mut second).await;
            let body = br#"[{"a":1,"p":"100.00","q":"0.01","T":1234,"m":false}]"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            second.write_all(response.as_bytes()).await.unwrap();
            second.write_all(body).await.unwrap();
        });

        let fetcher = HistoricalDataFetcher::with_request_timeout(
            MarketKind::Spot,
            Arc::new(CircuitBreaker::new("retry-test")),
            Arc::new(MetricsCollector::new()),
            format!("http://{address}"),
            Duration::from_secs(1),
        );
        let trades = fetcher.fetch_recent_trades("BTCUSDT", 1).await.unwrap();

        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].timestamp, 1234);
        server.await.unwrap();
    }
}
