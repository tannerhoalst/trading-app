#![allow(dead_code)]

use crate::storage::StoredTrade;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::Deserialize;
use std::error::Error;
use std::time::Duration;
use tracing::{error, info};

/// Binance historical trade data fetcher
/// Handles downloading and processing historical trade data to fill gaps
pub struct HistoricalDataFetcher {
    client: Client,
    symbol: String,
}

#[derive(Debug, Deserialize)]
struct BinanceHistoricalTrade {
    #[serde(rename = "id")]
    _id: u64,
    #[serde(rename = "price")]
    price: String,
    #[serde(rename = "qty")]
    quantity: String,
    #[serde(rename = "time")]
    timestamp: u64,
    #[serde(rename = "isBuyerMaker")]
    is_buyer_maker: bool,
}

impl HistoricalDataFetcher {
    /// Creates a new historical data fetcher for the specified symbol
    pub fn new(symbol: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("Failed to create HTTP client");

        Self {
            client,
            symbol: symbol.into(),
        }
    }

    /// Fetches trades between two timestamps (in milliseconds)
    /// Binance API limits: max 1000 trades per request
    pub async fn fetch_trades_range(
        &self,
        start_time: u64,
        end_time: u64,
    ) -> Result<Vec<StoredTrade>, Box<dyn Error + Send + Sync>> {
        let mut all_trades = Vec::new();
        let mut current_start = start_time;

        // Binance spot API endpoint
        let base_url = "https://api.binance.com/api/v3/trades";

        while current_start < end_time {
            let url = format!(
                "{}?symbol={}&startTime={}&endTime={}&limit=1000",
                base_url, self.symbol, current_start, end_time
            );

            info!(
                "Fetching historical trades from {} to {}",
                DateTime::<Utc>::from_timestamp_millis(current_start as i64)
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_else(|| "invalid".to_string()),
                DateTime::<Utc>::from_timestamp_millis(end_time as i64)
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_else(|| "invalid".to_string())
            );

            let response = self.client.get(&url).send().await?;

            if !response.status().is_success() {
                let status = response.status();
                let error_text = response
                    .text()
                    .await
                    .unwrap_or_else(|_| "Unknown error".to_string());
                error!("Binance API error: {} - {}", status, error_text);
                return Err(format!("Binance API error: {} - {}", status, error_text).into());
            }

            let trades: Vec<BinanceHistoricalTrade> = response.json().await?;

            if trades.is_empty() {
                break;
            }

            // Convert to StoredTrade format
            for trade in &trades {
                let stored_trade = StoredTrade::new(
                    (trade.price.parse::<f64>().unwrap_or(0.0) * 100.0) as u64,
                    (trade.quantity.parse::<f64>().unwrap_or(0.0) * 100000000.0) as u64,
                    trade.is_buyer_maker,
                    trade.timestamp,
                );
                all_trades.push(stored_trade);
            }

            // Update start time for next batch
            if let Some(last_trade) = trades.last() {
                current_start = last_trade.timestamp + 1;
            } else {
                break;
            }

            // Rate limiting: Binance has weight limits
            // Weight for trades endpoint: 10
            // Max weight per minute: 1200
            // Be conservative and add a small delay
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        info!("Fetched {} historical trades", all_trades.len());
        Ok(all_trades)
    }

    /// Fetches recent trades (up to last 500 trades)
    /// Useful for quick gap filling after short disconnections
    pub async fn fetch_recent_trades(
        &self,
    ) -> Result<Vec<StoredTrade>, Box<dyn Error + Send + Sync>> {
        let url = format!(
            "https://api.binance.com/api/v3/trades?symbol={}&limit=500",
            self.symbol
        );

        info!("Fetching recent trades for {}", self.symbol);

        let response = self.client.get(&url).send().await?;

        if !response.status().is_success() {
            let status = response.status();
            let error_text = response
                .text()
                .await
                .unwrap_or_else(|_| "Unknown error".to_string());
            return Err(format!("Binance API error: {} - {}", status, error_text).into());
        }

        let trades: Vec<BinanceHistoricalTrade> = response.json().await?;

        let stored_trades: Vec<StoredTrade> = trades
            .into_iter()
            .map(|trade| {
                StoredTrade::new(
                    (trade.price.parse::<f64>().unwrap_or(0.0) * 100.0) as u64,
                    (trade.quantity.parse::<f64>().unwrap_or(0.0) * 100000000.0) as u64,
                    trade.is_buyer_maker,
                    trade.timestamp,
                )
            })
            .collect();

        info!("Fetched {} recent trades", stored_trades.len());
        Ok(stored_trades)
    }

    /// Checks if there's a gap between the last stored trade and current time
    /// Returns the gap duration in milliseconds
    pub fn detect_gap(last_timestamp: u64) -> u64 {
        let now = current_unix_time();
        if now > last_timestamp {
            now - last_timestamp
        } else {
            0
        }
    }

    /// Determines if a gap is significant enough to warrant historical data fetch
    /// Returns true if gap is more than 5 seconds
    pub fn is_significant_gap(gap_ms: u64) -> bool {
        gap_ms > 5000
    }
}

/// Helper function to get current Unix timestamp in milliseconds
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gap_detection() {
        let last_timestamp = current_unix_time() - 10000; // 10 seconds ago
        let gap = HistoricalDataFetcher::detect_gap(last_timestamp);
        assert!(gap >= 9000 && gap <= 11000); // Allow some timing variance
    }

    #[test]
    fn test_significant_gap() {
        assert!(HistoricalDataFetcher::is_significant_gap(6000));
        assert!(!HistoricalDataFetcher::is_significant_gap(4000));
    }
}
