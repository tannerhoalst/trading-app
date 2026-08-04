use crate::error::{Result, TradingError};
use parking_lot::RwLock;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, warn};

/// Token bucket rate limiter with sliding window
#[derive(Debug, Clone)]
pub struct RateLimiter {
    /// Maximum requests allowed in the window
    max_requests: u32,
    /// Time window duration
    window: Duration,
    /// Request timestamps
    requests: Arc<RwLock<VecDeque<Instant>>>,
    /// Name for logging
    name: String,
}

impl RateLimiter {
    /// Creates a new rate limiter
    pub fn new(name: impl Into<String>, max_requests: u32, window_seconds: u64) -> Self {
        Self {
            max_requests,
            window: Duration::from_secs(window_seconds),
            requests: Arc::new(RwLock::new(VecDeque::new())),
            name: name.into(),
        }
    }

    /// Checks if a request can be made without violating rate limits
    pub fn check_rate_limit(&self) -> Result<()> {
        let now = Instant::now();
        let mut requests = self.requests.write();

        // Remove expired requests
        while let Some(&front) = requests.front() {
            if now.duration_since(front) > self.window {
                let _ = requests.pop_front();
            } else {
                break;
            }
        }

        // Check if we're at the limit
        if requests.len() >= self.max_requests as usize {
            let oldest = requests.front().copied().unwrap_or(now);
            let wait_time = self.window - now.duration_since(oldest);

            warn!(
                "[{}] Rate limit exceeded: {} requests in {:?}, wait {:?}",
                self.name,
                requests.len(),
                self.window,
                wait_time
            );

            return Err(TradingError::RateLimitExceeded(format!(
                "Rate limit exceeded: {} requests in {}ms, retry after {}ms",
                self.max_requests,
                self.window.as_millis(),
                wait_time.as_millis()
            )));
        }

        // Add the new request
        requests.push_back(now);

        debug!(
            "[{}] Rate limit check passed: {}/{} requests",
            self.name,
            requests.len(),
            self.max_requests
        );

        Ok(())
    }

    /// Attempts to acquire a permit for making a request
    pub async fn acquire(&self) -> Result<()> {
        loop {
            match self.check_rate_limit() {
                Ok(()) => return Ok(()),
                Err(TradingError::RateLimitExceeded(_)) => {
                    // Calculate backoff time
                    let now = Instant::now();
                    let wait_time = {
                        let requests = self.requests.read();

                        if let Some(&oldest) = requests.front() {
                            self.window - now.duration_since(oldest)
                        } else {
                            // No requests in window, can proceed
                            return Ok(());
                        }
                    }; // Lock is dropped here

                    debug!("[{}] Rate limited, waiting {:?}", self.name, wait_time);

                    tokio::time::sleep(wait_time).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Gets the current number of requests in the window
    pub fn current_count(&self) -> usize {
        let now = Instant::now();
        let mut requests = self.requests.write();

        // Clean up old requests
        while let Some(&front) = requests.front() {
            if now.duration_since(front) > self.window {
                let _ = requests.pop_front();
            } else {
                break;
            }
        }

        requests.len()
    }

    /// Gets the remaining capacity
    pub fn remaining_capacity(&self) -> u32 {
        let current = self.current_count() as u32;
        self.max_requests.saturating_sub(current)
    }
}

/// Manages multiple rate limiters for different API endpoints
#[derive(Clone)]
pub struct RateLimiterManager {
    /// Default rate limiter for general API calls
    default: RateLimiter,
    /// Specific rate limiters for different endpoints
    limiters: Arc<RwLock<std::collections::HashMap<String, RateLimiter>>>,
}

impl RateLimiterManager {
    /// Creates a new rate limiter manager with Binance limits
    pub fn new_binance() -> Self {
        // Binance API weight limits:
        // - 1200 weight per minute for REST API
        // - Most endpoints are 1-10 weight
        // We'll be conservative and assume 10 weight per request
        let default = RateLimiter::new("binance_default", 120, 60);

        let mut limiters = std::collections::HashMap::new();

        // Specific limits for different endpoints
        let _ = limiters.insert(
            "/fapi/v1/aggTrades".to_string(),
            RateLimiter::new("binance_trades", 20, 60), // Weight: 10
        );

        let _ = limiters.insert(
            "/fapi/v1/openInterest".to_string(),
            RateLimiter::new("binance_oi", 100, 60), // Weight: 1
        );
        let _ = limiters.insert(
            "/fapi/v1/klines".to_string(),
            RateLimiter::new("binance_futures_klines", 100, 60),
        );
        let _ = limiters.insert(
            "/futures/data/openInterestHist".to_string(),
            RateLimiter::new("binance_oi_hist", 60, 60), // Weight: 1
        );

        let _ = limiters.insert(
            "/api/v3/trades".to_string(),
            RateLimiter::new("binance_spot_trades", 20, 60), // Weight: 10
        );
        let _ = limiters.insert(
            "/api/v3/klines".to_string(),
            RateLimiter::new("binance_spot_klines", 100, 60),
        );
        let _ = limiters.insert(
            "/api/v3/ticker/bookTicker".to_string(),
            RateLimiter::new("binance_spot_book", 120, 60), // Weight: 1
        );
        let _ = limiters.insert(
            "/api/v3/depth".to_string(),
            RateLimiter::new("binance_spot_depth", 4, 60), // Limit 5000 has high request weight
        );
        let _ = limiters.insert(
            "/fapi/v1/ticker/bookTicker".to_string(),
            RateLimiter::new("binance_futures_book", 120, 60), // Weight: 1
        );
        let _ = limiters.insert(
            "/fapi/v1/premiumIndex".to_string(),
            RateLimiter::new("binance_mark_price", 120, 60), // Weight: 1
        );
        let _ = limiters.insert(
            "/fapi/v1/markPriceKlines".to_string(),
            RateLimiter::new("binance_mark_price_klines", 60, 60), // Weight: 1
        );

        Self {
            default,
            limiters: Arc::new(RwLock::new(limiters)),
        }
    }

    /// Acquires a permit for the specified endpoint
    pub async fn acquire(&self, endpoint: &str) -> Result<()> {
        // Check if we have a specific limiter for this endpoint
        let limiter = {
            let limiters = self.limiters.read();
            limiters.get(endpoint).cloned()
        }; // Lock is dropped here

        if let Some(limiter) = limiter {
            return limiter.acquire().await;
        }

        // Use default limiter
        self.default.acquire().await
    }

    /// Gets metrics for all rate limiters
    pub fn get_metrics(&self) -> Vec<(String, usize, u32)> {
        let mut metrics = vec![(
            "default".to_string(),
            self.default.current_count(),
            self.default.remaining_capacity(),
        )];

        let limiters = self.limiters.read();
        for (endpoint, limiter) in limiters.iter() {
            metrics.push((
                endpoint.clone(),
                limiter.current_count(),
                limiter.remaining_capacity(),
            ));
        }

        metrics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_rate_limiter() {
        let limiter = RateLimiter::new("test", 3, 1);

        // Should allow 3 requests
        assert!(limiter.check_rate_limit().is_ok());
        assert!(limiter.check_rate_limit().is_ok());
        assert!(limiter.check_rate_limit().is_ok());

        // 4th request should fail
        assert!(matches!(
            limiter.check_rate_limit(),
            Err(TradingError::RateLimitExceeded(_))
        ));

        // Wait for window to expire
        tokio::time::sleep(Duration::from_secs(2)).await;

        // Should allow requests again
        assert!(limiter.check_rate_limit().is_ok());
    }

    #[tokio::test]
    async fn test_acquire_waits() {
        let limiter = RateLimiter::new("test", 2, 1);

        // Fill up the limit
        limiter.check_rate_limit().unwrap();
        limiter.check_rate_limit().unwrap();

        // This should wait and then succeed
        let start = Instant::now();
        limiter.acquire().await.unwrap();
        let elapsed = start.elapsed();

        // Should have waited approximately 1 second
        assert!(elapsed >= Duration::from_millis(900));
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn test_rate_limiter_exceeds_limit() {
        let limiter = RateLimiter::new("test", 2, 60);
        assert!(limiter.check_rate_limit().is_ok());
        assert!(limiter.check_rate_limit().is_ok());
        let err = limiter.check_rate_limit().unwrap_err();
        match err {
            TradingError::RateLimitExceeded(_) => {}
            other => panic!("unexpected error: {:?}", other),
        }
    }
}
