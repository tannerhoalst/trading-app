use crate::error::{Result, TradingError};
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Circuit breaker states
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// Configuration for circuit breaker
#[derive(Debug, Clone)]
pub struct CircuitBreakerConfig {
    /// Number of failures before opening circuit
    pub failure_threshold: u32,
    /// Success threshold to close circuit from half-open
    pub success_threshold: u32,
    /// Time window for counting failures
    pub window_duration: Duration,
    /// Timeout before attempting half-open
    pub timeout_duration: Duration,
    /// Maximum concurrent requests in half-open state
    pub half_open_max_requests: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            success_threshold: 2,
            window_duration: Duration::from_secs(60),
            timeout_duration: Duration::from_secs(30),
            half_open_max_requests: 3,
        }
    }
}

/// Internal state for circuit breaker
#[derive(Debug)]
struct CircuitBreakerState {
    state: CircuitState,
    failure_count: u32,
    success_count: u32,
    last_failure_time: Option<Instant>,
    last_state_change: Instant,
    half_open_requests: u32,
}

/// Thread-safe circuit breaker for protecting external service calls
#[derive(Clone)]
pub struct CircuitBreaker {
    name: String,
    config: CircuitBreakerConfig,
    state: Arc<RwLock<CircuitBreakerState>>,
    metrics: Arc<parking_lot::Mutex<CircuitBreakerMetrics>>,
}

/// Metrics for circuit breaker monitoring
#[derive(Debug, Default, Clone, Copy)]
pub struct CircuitBreakerMetrics {
    pub total_requests: u64,
    pub successful_requests: u64,
    pub failed_requests: u64,
    pub rejected_requests: u64,
    pub state_changes: u64,
}

impl CircuitBreaker {
    /// Create a new circuit breaker with default config
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_config(name, CircuitBreakerConfig::default())
    }

    /// Create a new circuit breaker with custom config
    pub fn with_config(name: impl Into<String>, config: CircuitBreakerConfig) -> Self {
        Self {
            name: name.into(),
            config,
            state: Arc::new(RwLock::new(CircuitBreakerState {
                state: CircuitState::Closed,
                failure_count: 0,
                success_count: 0,
                last_failure_time: None,
                last_state_change: Instant::now(),
                half_open_requests: 0,
            })),
            metrics: Arc::new(parking_lot::Mutex::new(CircuitBreakerMetrics::default())),
        }
    }

    /// Check if request should be allowed
    pub fn should_allow(&self) -> Result<()> {
        let mut state = self.state.write();
        let now = Instant::now();

        // Update metrics
        {
            let mut metrics = self.metrics.lock();
            metrics.total_requests += 1;
        }

        // Check if we should transition states
        self.check_state_transition(&mut state, now);

        match state.state {
            CircuitState::Closed => Ok(()),
            CircuitState::Open => {
                let mut metrics = self.metrics.lock();
                metrics.rejected_requests += 1;
                Err(TradingError::CircuitBreakerOpen(format!(
                    "Circuit breaker '{}' is open",
                    self.name
                )))
            }
            CircuitState::HalfOpen => {
                if state.half_open_requests < self.config.half_open_max_requests {
                    state.half_open_requests += 1;
                    Ok(())
                } else {
                    let mut metrics = self.metrics.lock();
                    metrics.rejected_requests += 1;
                    Err(TradingError::CircuitBreakerOpen(format!(
                        "Circuit breaker '{}' half-open limit reached",
                        self.name
                    )))
                }
            }
        }
    }

    /// Record a successful request
    pub fn record_success(&self) {
        let mut state = self.state.write();
        let mut metrics = self.metrics.lock();
        metrics.successful_requests += 1;

        match state.state {
            CircuitState::HalfOpen => {
                state.success_count += 1;
                state.half_open_requests = state.half_open_requests.saturating_sub(1);

                if state.success_count >= self.config.success_threshold {
                    self.transition_to_closed(&mut state, &mut metrics);
                }
            }
            CircuitState::Closed => {
                // Reset failure count on success in closed state
                state.failure_count = 0;
            }
            _ => {}
        }
    }

    /// Record a failed request
    pub fn record_failure(&self) {
        let mut state = self.state.write();
        let mut metrics = self.metrics.lock();
        let now = Instant::now();

        metrics.failed_requests += 1;
        state.last_failure_time = Some(now);

        match state.state {
            CircuitState::Closed => {
                state.failure_count += 1;

                if state.failure_count >= self.config.failure_threshold {
                    self.transition_to_open(&mut state, &mut metrics, now);
                }
            }
            CircuitState::HalfOpen => {
                state.half_open_requests = state.half_open_requests.saturating_sub(1);
                self.transition_to_open(&mut state, &mut metrics, now);
            }
            _ => {}
        }
    }

    /// Execute a function with circuit breaker protection
    pub async fn call<F, T, Fut>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        self.should_allow()?;

        match f().await {
            Ok(result) => {
                self.record_success();
                Ok(result)
            }
            Err(e @ TradingError::HistoryNotSelected(_)) => {
                // A local scheduling decision is neither an exchange failure nor a success.
                let mut state = self.state.write();
                state.half_open_requests = state.half_open_requests.saturating_sub(1);
                Err(e)
            }
            Err(e) => {
                self.record_failure();
                Err(e)
            }
        }
    }

    /// Get current state
    pub fn current_state(&self) -> CircuitState {
        self.state.read().state
    }

    /// Get metrics
    pub fn metrics(&self) -> CircuitBreakerMetrics {
        *self.metrics.lock()
    }

    /// Check if state should transition
    fn check_state_transition(&self, state: &mut CircuitBreakerState, now: Instant) {
        match state.state {
            CircuitState::Open => {
                if now.duration_since(state.last_state_change) >= self.config.timeout_duration {
                    self.transition_to_half_open(state);
                }
            }
            CircuitState::Closed => {
                // Check if failures are outside the window
                if let Some(last_failure) = state.last_failure_time {
                    if now.duration_since(last_failure) > self.config.window_duration {
                        state.failure_count = 0;
                    }
                }
            }
            _ => {}
        }
    }

    fn transition_to_open(
        &self,
        state: &mut CircuitBreakerState,
        metrics: &mut CircuitBreakerMetrics,
        now: Instant,
    ) {
        tracing::warn!(
            "Circuit breaker '{}' transitioning to OPEN state",
            self.name
        );
        state.state = CircuitState::Open;
        state.last_state_change = now;
        state.failure_count = 0;
        state.success_count = 0;
        metrics.state_changes += 1;
    }

    fn transition_to_half_open(&self, state: &mut CircuitBreakerState) {
        tracing::info!(
            "Circuit breaker '{}' transitioning to HALF-OPEN state",
            self.name
        );
        state.state = CircuitState::HalfOpen;
        state.last_state_change = Instant::now();
        state.success_count = 0;
        state.failure_count = 0;
        state.half_open_requests = 0;
    }

    fn transition_to_closed(
        &self,
        state: &mut CircuitBreakerState,
        metrics: &mut CircuitBreakerMetrics,
    ) {
        tracing::info!(
            "Circuit breaker '{}' transitioning to CLOSED state",
            self.name
        );
        state.state = CircuitState::Closed;
        state.last_state_change = Instant::now();
        state.failure_count = 0;
        state.success_count = 0;
        metrics.state_changes += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deselected_history_does_not_fail_or_exhaust_half_open_probes() {
        let cb = CircuitBreaker::with_config(
            "selection",
            CircuitBreakerConfig {
                failure_threshold: 1,
                timeout_duration: Duration::ZERO,
                half_open_max_requests: 1,
                ..CircuitBreakerConfig::default()
            },
        );
        cb.record_failure();
        for _ in 0..3 {
            let result: Result<()> = cb
                .call(|| async { Err(TradingError::HistoryNotSelected("ENAUSDT".into())) })
                .await;
            assert!(matches!(result, Err(TradingError::HistoryNotSelected(_))));
            assert_eq!(cb.current_state(), CircuitState::HalfOpen);
        }
        assert_eq!(cb.metrics().failed_requests, 1);
        assert_eq!(cb.metrics().successful_requests, 0);
        assert_eq!(cb.metrics().rejected_requests, 0);
    }

    #[tokio::test]
    async fn test_circuit_breaker_transitions() {
        let config = CircuitBreakerConfig {
            failure_threshold: 2,
            success_threshold: 2,
            window_duration: Duration::from_secs(60),
            timeout_duration: Duration::from_millis(100),
            half_open_max_requests: 1,
        };

        let cb = CircuitBreaker::with_config("test", config);

        // Initially closed
        assert_eq!(cb.current_state(), CircuitState::Closed);

        // Record failures to open circuit
        cb.record_failure();
        cb.record_failure();
        assert_eq!(cb.current_state(), CircuitState::Open);

        // Should reject requests when open
        assert!(cb.should_allow().is_err());

        // Wait for timeout to transition to half-open
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(cb.should_allow().is_ok());

        // Record success to close circuit
        cb.record_success();
        cb.record_success();
        assert_eq!(cb.current_state(), CircuitState::Closed);
    }
}
