use crate::circuit_breaker::CircuitBreaker;
use crate::error::{Result, TradingError};
use crate::metrics::{MetricsCollector, PerfTimer};
use crate::storage::StoredTrade;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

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
    circuit_breaker: Arc<CircuitBreaker>,
    metrics: Arc<MetricsCollector>,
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
        Self {
            circuit_breaker,
            metrics,
            api_base_url,
            market,
        }
    }

    #[must_use]
    pub fn api_base_url(&self) -> &str {
        &self.api_base_url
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
                    if let Some(stored) = Self::to_stored_trade(trade) {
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

    fn to_stored_trade(trade: BinanceHistoricalTrade) -> Option<StoredTrade> {
        let price = trade.price.parse::<f64>().ok()?;
        let quantity = trade.quantity.parse::<f64>().ok()?;
        if !price.is_finite() || !quantity.is_finite() || price <= 0.0 || quantity <= 0.0 {
            return None;
        }
        Some(StoredTrade::new(
            (price * 100.0) as u64,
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

        let start = std::time::Instant::now();
        let client = reqwest::Client::new();

        let response = client
            .get(&url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

        let status = response.status().as_u16();
        let duration_ms = start.elapsed().as_millis() as f64;

        self.metrics
            .record_api_request(self.market.agg_trades_path(), "GET", duration_ms, status);

        if !response.status().is_success() {
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance API rate limit exceeded (1200/60s)".to_string(),
                ));
            }

            return Err(TradingError::ApiError(format!(
                "Failed to fetch recent trades from Binance: {}",
                response.status()
            )));
        }

        let binance_trades: Vec<BinanceHistoricalTrade> = response
            .json()
            .await
            .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

        let mut trades = Vec::with_capacity(binance_trades.len());
        for trade in binance_trades {
            let price = trade.price.parse::<f64>().unwrap_or(0.0);
            let quantity = trade.quantity.parse::<f64>().unwrap_or(0.0);

            trades.push(StoredTrade::new(
                (price * 100.0) as u64,
                (quantity * 100000000.0) as u64,
                trade.is_buyer_maker,
                trade.timestamp,
            ));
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

        let start = std::time::Instant::now();
        let client = reqwest::Client::new();

        let response = client
            .get(&url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

        let status = response.status().as_u16();
        let duration_ms = start.elapsed().as_millis() as f64;

        // Record metrics
        self.metrics
            .record_api_request(self.market.agg_trades_path(), "GET", duration_ms, status);

        if !response.status().is_success() {
            // Check for rate limiting
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance API rate limit exceeded (1200/60s)".to_string(),
                ));
            }

            return Err(TradingError::ApiError(format!(
                "Failed to fetch historical data from Binance: {}",
                response.status()
            )));
        }

        let binance_trades: Vec<BinanceHistoricalTrade> = response
            .json()
            .await
            .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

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
        self.fetch_trades_url(&url).await
    }

    async fn fetch_trades_url(&self, url: &str) -> Result<Vec<BinanceHistoricalTrade>> {
        let start = std::time::Instant::now();
        let response = reqwest::Client::new()
            .get(url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|error| TradingError::ApiError(format!("Request failed: {error}")))?;
        let status = response.status().as_u16();
        self.metrics.record_api_request(
            self.market.agg_trades_path(),
            "GET",
            start.elapsed().as_millis() as f64,
            status,
        );
        if !response.status().is_success() {
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance aggregate-trade rate limit exceeded".to_string(),
                ));
            }
            return Err(TradingError::ApiError(format!(
                "Failed to fetch historical data from Binance: {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|error| TradingError::ApiError(format!("Invalid Binance response: {error}")))
    }

    /// Fill data gap with historical trades
    pub async fn fill_gap(
        &self,
        symbol: &str,
        gap_start: u64,
        gap_end: u64,
    ) -> Result<Vec<StoredTrade>> {
        // Detect significant gaps
        let gap_duration_ms = gap_end - gap_start;

        if gap_duration_ms < 5000 {
            // Gap too small to worry about
            return Ok(Vec::new());
        }

        if gap_duration_ms > 3600000 {
            // Gap larger than 1 hour - log as data gap
            return Err(TradingError::DataGap(gap_start, gap_end));
        }

        tracing::info!(
            "Filling data gap of {} ms from {} to {}",
            gap_duration_ms,
            gap_start,
            gap_end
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
                Err(e) => {
                    tracing::error!(
                        "Failed to fetch batch from {} to {}: {}",
                        current_start,
                        current_end,
                        e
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
            "Backfilled {} trades for the last {} hours",
            all_trades.len(),
            hours
        );

        Ok(all_trades)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

        // Small gap should return empty
        let result = fetcher.fill_gap("BTCUSDT", 1000, 3000).await;
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty());

        // Large gap should return error
        let result = fetcher.fill_gap("BTCUSDT", 1000, 3700000).await;
        assert!(matches!(result, Err(TradingError::DataGap(_, _))));
    }
}
