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

/// Each phase owns only the counters that are meaningful in that phase.
#[derive(Debug)]
enum Phase {
    Closed {
        failures: u32,
        last_failure: Option<Instant>,
    },
    Open {
        since: Instant,
    },
    HalfOpen {
        successes: u32,
        in_flight: u32,
    },
}
impl Phase {
    fn status(&self) -> CircuitState {
        match self {
            Self::Closed { .. } => CircuitState::Closed,
            Self::Open { .. } => CircuitState::Open,
            Self::HalfOpen { .. } => CircuitState::HalfOpen,
        }
    }
}
#[derive(Debug)]
struct CircuitBreakerState {
    phase: Phase,
    generation: u64,
}

/// Admission belongs to one circuit generation. Dropping a cancelled request releases its probe.
struct RequestPermit<'a> {
    breaker: &'a CircuitBreaker,
    generation: Option<u64>,
}
impl RequestPermit<'_> {
    fn finish(mut self, outcome: bool) {
        self.breaker
            .complete(self.generation.take().unwrap(), Some(outcome));
    }
}
impl Drop for RequestPermit<'_> {
    fn drop(&mut self) {
        if let Some(generation) = self.generation.take() {
            self.breaker.complete(generation, None);
        }
    }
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
                phase: Phase::Closed {
                    failures: 0,
                    last_failure: None,
                },
                generation: 0,
            })),
            metrics: Arc::new(parking_lot::Mutex::new(CircuitBreakerMetrics::default())),
        }
    }

    fn acquire(&self) -> Result<RequestPermit<'_>> {
        let mut state = self.state.write();
        let mut metrics = self.metrics.lock();
        let now = Instant::now();
        metrics.total_requests += 1;
        if matches!(state.phase, Phase::Open { since } if now.duration_since(since) >= self.config.timeout_duration)
        {
            self.transition(
                &mut state,
                &mut metrics,
                Phase::HalfOpen {
                    successes: 0,
                    in_flight: 0,
                },
            );
        }
        let allowed = match &mut state.phase {
            Phase::Closed {
                failures,
                last_failure,
            } => {
                if last_failure
                    .is_some_and(|last| now.duration_since(last) > self.config.window_duration)
                {
                    *failures = 0;
                    *last_failure = None;
                }
                true
            }
            Phase::HalfOpen { in_flight, .. }
                if *in_flight < self.config.half_open_max_requests =>
            {
                *in_flight += 1;
                true
            }
            _ => false,
        };
        if !allowed {
            metrics.rejected_requests += 1;
            return Err(TradingError::CircuitBreakerOpen(format!(
                "Circuit breaker '{}' rejects requests in {:?}",
                self.name,
                state.phase.status()
            )));
        }
        Ok(RequestPermit {
            breaker: self,
            generation: Some(state.generation),
        })
    }

    fn complete(&self, generation: u64, outcome: Option<bool>) {
        let mut state = self.state.write();
        let mut metrics = self.metrics.lock();
        match outcome {
            Some(true) => metrics.successful_requests += 1,
            Some(false) => metrics.failed_requests += 1,
            None => {} // Cancellation / chart deselection is not an exchange outcome.
        }
        // A late request cannot close a newer open circuit or consume a new probe's slot.
        if state.generation != generation {
            return;
        }
        let now = Instant::now();
        let next = match &mut state.phase {
            Phase::Closed {
                failures,
                last_failure,
            } => {
                match outcome {
                    Some(true) => {
                        *failures = 0;
                        *last_failure = None;
                    }
                    Some(false) => {
                        if last_failure.is_some_and(|last| {
                            now.duration_since(last) > self.config.window_duration
                        }) {
                            *failures = 0;
                        }
                        *failures = failures.saturating_add(1);
                        *last_failure = Some(now);
                    }
                    None => {}
                }
                (*failures >= self.config.failure_threshold && outcome == Some(false))
                    .then_some(Phase::Open { since: now })
            }
            Phase::HalfOpen {
                successes,
                in_flight,
            } => {
                *in_flight = in_flight.saturating_sub(1);
                match outcome {
                    Some(false) => Some(Phase::Open { since: now }),
                    Some(true) => {
                        *successes += 1;
                        (*successes >= self.config.success_threshold).then_some(Phase::Closed {
                            failures: 0,
                            last_failure: None,
                        })
                    }
                    None => None,
                }
            }
            Phase::Open { .. } => None,
        };
        if let Some(next) = next {
            self.transition(&mut state, &mut metrics, next);
        }
    }

    fn transition(
        &self,
        state: &mut CircuitBreakerState,
        metrics: &mut CircuitBreakerMetrics,
        next: Phase,
    ) {
        tracing::info!(event = "circuit.transition", circuit = %self.name, from = ?state.phase.status(), to = ?next.status(), "circuit breaker changed state");
        state.generation = state.generation.wrapping_add(1);
        state.phase = next;
        metrics.state_changes += 1;
    }

    /// Execute with a cancellation-safe admission permit.
    pub async fn call<F, T, Fut>(&self, f: F) -> Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let permit = self.acquire()?;
        let result = f().await;
        match &result {
            Ok(_) => permit.finish(true),
            Err(TradingError::HistoryNotSelected(_)) => drop(permit),
            Err(_) => permit.finish(false),
        }
        result
    }
    pub fn current_state(&self) -> CircuitState {
        self.state.read().phase.status()
    }
    pub fn metrics(&self) -> CircuitBreakerMetrics {
        *self.metrics.lock()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn breaker() -> CircuitBreaker {
        CircuitBreaker::with_config(
            "test",
            CircuitBreakerConfig {
                failure_threshold: 1,
                success_threshold: 2,
                timeout_duration: Duration::ZERO,
                half_open_max_requests: 1,
                ..CircuitBreakerConfig::default()
            },
        )
    }
    fn open(cb: &CircuitBreaker) {
        cb.acquire().unwrap().finish(false);
    }

    #[tokio::test]
    async fn deselection_and_cancellation_release_probes_without_counting_outcomes() {
        let cb = breaker();
        open(&cb);
        for _ in 0..3 {
            let result: Result<()> = cb
                .call(|| async { Err(TradingError::HistoryNotSelected("ENAUSDT".into())) })
                .await;
            assert!(matches!(result, Err(TradingError::HistoryNotSelected(_))));
            let pending = cb.call(std::future::pending::<Result<()>>);
            assert!(tokio::time::timeout(Duration::from_millis(1), pending)
                .await
                .is_err());
        }
        assert_eq!(cb.current_state(), CircuitState::HalfOpen);
        assert_eq!(cb.metrics().failed_requests, 1);
        assert_eq!(cb.metrics().successful_requests, 0);
        assert_eq!(cb.metrics().rejected_requests, 0);
        assert!(cb.call(|| async { Ok(()) }).await.is_ok());
    }
    #[test]
    fn success_and_failure_only_affect_the_admitting_generation() {
        let cb = breaker();
        let late_closed = cb.acquire().unwrap();
        open(&cb);
        let probe = cb.acquire().unwrap();
        late_closed.finish(true);
        assert_eq!(cb.current_state(), CircuitState::HalfOpen);
        assert!(cb.acquire().is_err()); // The late completion did not release the current probe.
        probe.finish(true);
        assert_eq!(cb.current_state(), CircuitState::HalfOpen);
        cb.acquire().unwrap().finish(true);
        assert_eq!(cb.current_state(), CircuitState::Closed);
    }
    #[test]
    fn old_probe_cancellation_cannot_release_a_new_generations_slot() {
        let cb = CircuitBreaker::with_config(
            "generations",
            CircuitBreakerConfig {
                half_open_max_requests: 2,
                ..breaker().config
            },
        );
        open(&cb);
        let old = cb.acquire().unwrap();
        cb.acquire().unwrap().finish(false); // Reopen while the first probe is pending.
        let new1 = cb.acquire().unwrap();
        let new2 = cb.acquire().unwrap();
        drop(old);
        assert!(cb.acquire().is_err());
        drop(new1);
        assert!(cb.acquire().is_ok());
        drop(new2);
    }
    #[test]
    fn a_slow_failure_does_not_count_failures_outside_the_window() {
        let cb = CircuitBreaker::with_config(
            "window",
            CircuitBreakerConfig {
                failure_threshold: 2,
                ..CircuitBreakerConfig::default()
            },
        );
        cb.acquire().unwrap().finish(false);
        let slow = cb.acquire().unwrap();
        cb.state.write().phase = Phase::Closed {
            failures: 1,
            last_failure: Some(Instant::now() - cb.config.window_duration - Duration::from_secs(1)),
        };
        slow.finish(false);
        assert_eq!(cb.current_state(), CircuitState::Closed);
        cb.acquire().unwrap().finish(false);
        assert_eq!(cb.current_state(), CircuitState::Open);
    }

    #[test]
    fn open_circuit_rejects_requests_until_timeout() {
        let cb = CircuitBreaker::with_config(
            "open",
            CircuitBreakerConfig {
                timeout_duration: Duration::from_secs(60),
                ..breaker().config
            },
        );
        open(&cb);
        assert!(cb.acquire().is_err());
        assert_eq!(cb.current_state(), CircuitState::Open);
        assert_eq!(cb.metrics().state_changes, 1);
    }
}
