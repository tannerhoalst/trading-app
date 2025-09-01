use crate::circuit_breaker::CircuitBreaker;
use crate::error::{Result, TradingError};
use crate::metrics::{MetricsCollector, PerfTimer};
use crate::storage::StoredTrade;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

/// Binance historical trade response
#[derive(Debug, Deserialize)]
struct BinanceHistoricalTrade {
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
}

impl HistoricalDataFetcher {
    pub fn new(
        circuit_breaker: Arc<CircuitBreaker>,
        metrics: Arc<MetricsCollector>,
        api_base_url: String,
    ) -> Self {
        Self {
            circuit_breaker,
            metrics,
            api_base_url,
        }
    }

    /// Fetch historical trades for a given time range
    pub async fn fetch_historical_trades(
        &self,
        symbol: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<StoredTrade>> {
        let timer = PerfTimer::new("fetch_historical_trades");
        
        // Use circuit breaker for API call
        let trades = self.circuit_breaker
            .call(|| async {
                self.fetch_trades_batch(symbol, start_time, end_time).await
            })
            .await?;
        
        timer.record_histogram("historical_fetch_duration");
        Ok(trades)
    }

    /// Fetch a batch of trades from Binance API
    async fn fetch_trades_batch(
        &self,
        symbol: &str,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<StoredTrade>> {
        let url = format!(
            "{}/fapi/v1/aggTrades?symbol={}&startTime={}&endTime={}&limit=1000",
            self.api_base_url, symbol, start_time, end_time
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
        self.metrics.record_api_request("/fapi/v1/aggTrades", "GET", duration_ms, status);
        
        if !response.status().is_success() {
            // Check for rate limiting
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance API rate limit exceeded (1200/60s)".to_string()
                ));
            }
            
            return Err(TradingError::ApiError(
                format!("Failed to fetch historical data from Binance: {}", response.status())
            ));
        }
        
        let binance_trades: Vec<BinanceHistoricalTrade> = response
            .json()
            .await
            .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;
        
        // Convert to StoredTrade format
        let trades: Vec<StoredTrade> = binance_trades
            .into_iter()
            .map(|t| {
                let price = t.price.parse::<f64>().unwrap_or(0.0);
                let quantity = t.quantity.parse::<f64>().unwrap_or(0.0);
                // Convert to integer format for storage (2 decimals for price, 8 for quantity)
                StoredTrade::new(
                    (price * 100.0) as u64,
                    (quantity * 100000000.0) as u64,
                    t.is_buyer_maker,
                    t.timestamp
                )
            })
            .collect();
        
        tracing::info!(
            "Fetched {} historical trades from {} to {}",
            trades.len(),
            DateTime::<Utc>::from_timestamp_millis(start_time as i64)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "invalid".to_string()),
            DateTime::<Utc>::from_timestamp_millis(end_time as i64)
                .map(|dt| dt.to_rfc3339())
                .unwrap_or_else(|| "invalid".to_string())
        );
        
        Ok(trades)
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
        self.fetch_historical_trades(symbol, gap_start, gap_end).await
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
            
            match self.fetch_historical_trades(symbol, current_start, current_end).await {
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