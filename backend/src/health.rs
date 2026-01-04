use crate::circuit_breaker::{CircuitBreaker, CircuitState};
use crate::metrics::MetricsCollector;
use axum::{
    extract::State,
    http::StatusCode,
    response::Json,
    routing::{get, Router},
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Health check status
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
}

/// Component health information
#[derive(Debug, Clone, Serialize)]
pub struct ComponentHealth {
    pub name: String,
    pub status: HealthStatus,
    pub message: Option<String>,
    pub last_check: u64,
    pub metrics: Option<serde_json::Value>,
}

/// System health response
#[derive(Debug, Clone, Serialize)]
pub struct SystemHealth {
    pub status: HealthStatus,
    pub uptime_seconds: u64,
    pub version: String,
    pub components: Vec<ComponentHealth>,
    pub memory_usage_mb: f64,
    pub cpu_usage_percent: f64,
    pub trade_stats: TradeStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct TradeStats {
    pub total_trades: u64,
    pub trades_per_second: f64,
    pub buffer_size: usize,
    pub storage_size_mb: f64,
}

/// Health check manager
#[derive(Clone)]
pub struct HealthManager {
    components: Arc<RwLock<Vec<ComponentHealth>>>,
    metrics: Arc<MetricsCollector>,
    start_time: std::time::Instant,
    circuit_breakers: Arc<RwLock<Vec<Arc<CircuitBreaker>>>>,
}

impl HealthManager {
    pub fn new(metrics: Arc<MetricsCollector>) -> Self {
        Self {
            components: Arc::new(RwLock::new(Vec::new())),
            metrics,
            start_time: std::time::Instant::now(),
            circuit_breakers: Arc::new(RwLock::new(Vec::new())),
        }
    }

    /// Register a circuit breaker for monitoring
    pub fn register_circuit_breaker(&self, cb: Arc<CircuitBreaker>) {
        self.circuit_breakers.write().push(cb);
    }

    /// Update component health
    pub fn update_component(
        &self,
        name: impl Into<String>,
        status: HealthStatus,
        message: Option<String>,
    ) {
        self.update_component_with_metrics(name, status, message, None);
    }

    /// Update component health with optional metrics.
    pub fn update_component_with_metrics(
        &self,
        name: impl Into<String>,
        status: HealthStatus,
        message: Option<String>,
        metrics: Option<serde_json::Value>,
    ) {
        let mut components = self.components.write();
        let name = name.into();
        let now = current_unix_time();

        if let Some(component) = components.iter_mut().find(|c| c.name == name) {
            component.status = status;
            component.message = message;
            component.last_check = now;
            component.metrics = metrics;
        } else {
            components.push(ComponentHealth {
                name,
                status,
                message,
                last_check: now,
                metrics,
            });
        }
    }

    /// Get overall system health
    pub fn get_system_health(&self) -> SystemHealth {
        let components = self.components.read().clone();

        // Check circuit breakers
        let mut cb_components = Vec::new();
        for cb in self.circuit_breakers.read().iter() {
            let status = match cb.current_state() {
                CircuitState::Closed => HealthStatus::Healthy,
                CircuitState::HalfOpen => HealthStatus::Degraded,
                CircuitState::Open => HealthStatus::Unhealthy,
            };

            let metrics = cb.metrics();
            cb_components.push(ComponentHealth {
                name: format!("circuit_breaker"),
                status,
                message: Some(format!("State: {:?}", cb.current_state())),
                last_check: current_unix_time(),
                metrics: Some(serde_json::json!({
                    "total_requests": metrics.total_requests,
                    "successful_requests": metrics.successful_requests,
                    "failed_requests": metrics.failed_requests,
                    "rejected_requests": metrics.rejected_requests,
                })),
            });
        }

        let mut all_components = components;
        all_components.extend(cb_components);

        // Determine overall status
        let overall_status = if all_components
            .iter()
            .any(|c| matches!(c.status, HealthStatus::Unhealthy))
        {
            HealthStatus::Unhealthy
        } else if all_components
            .iter()
            .any(|c| matches!(c.status, HealthStatus::Degraded))
        {
            HealthStatus::Degraded
        } else {
            HealthStatus::Healthy
        };

        // Get system metrics
        let mem_info = sys_info::mem_info().unwrap_or(sys_info::MemInfo {
            total: 0,
            free: 0,
            avail: 0,
            buffers: 0,
            cached: 0,
            swap_total: 0,
            swap_free: 0,
        });
        let memory_usage_mb = ((mem_info.total - mem_info.free) / 1024) as f64;

        let cpu_usage = self.metrics.cpu_usage_percent();

        let trade_stats = self.metrics.trade_stats();
        let total_trades: u64 = trade_stats.values().sum();
        let uptime = self.start_time.elapsed().as_secs();
        let trades_per_second = if uptime > 0 {
            total_trades as f64 / uptime as f64
        } else {
            0.0
        };

        SystemHealth {
            status: overall_status,
            uptime_seconds: uptime,
            version: env!("CARGO_PKG_VERSION").to_string(),
            components: all_components,
            memory_usage_mb,
            cpu_usage_percent: cpu_usage,
            trade_stats: TradeStats {
                total_trades,
                trades_per_second,
                buffer_size: self.metrics.buffer_size(),
                storage_size_mb: self.metrics.storage_size_bytes() as f64 / 1_048_576.0,
            },
        }
    }

    /// Perform a health check
    pub async fn check_health(&self) -> HealthStatus {
        // Check WebSocket connections
        // This would be updated by the WebSocket handlers

        // Check storage health
        // This would check if storage is writable

        // Check memory usage
        if let Ok(mem_info) = sys_info::mem_info() {
            let used_pct =
                ((mem_info.total - mem_info.free) as f64 / mem_info.total as f64) * 100.0;
            if used_pct > 90.0 {
                self.update_component(
                    "memory",
                    HealthStatus::Unhealthy,
                    Some(format!("Memory usage critical: {:.1}%", used_pct)),
                );
            } else if used_pct > 75.0 {
                self.update_component(
                    "memory",
                    HealthStatus::Degraded,
                    Some(format!("Memory usage high: {:.1}%", used_pct)),
                );
            } else {
                self.update_component(
                    "memory",
                    HealthStatus::Healthy,
                    Some(format!("Memory usage normal: {:.1}%", used_pct)),
                );
            }
        }

        self.get_system_health().status
    }
}

/// Create health check routes
pub fn health_routes(health_manager: Arc<HealthManager>) -> Router {
    Router::new()
        .route("/health", get(health_check))
        .route("/health/detailed", get(detailed_health))
        .route("/health/liveness", get(liveness_check))
        .route("/health/readiness", get(readiness_check))
        .with_state(health_manager)
}

/// Basic health check endpoint
async fn health_check(
    State(health): State<Arc<HealthManager>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let status = health.check_health().await;

    let _status_code = match status {
        HealthStatus::Healthy => StatusCode::OK,
        HealthStatus::Degraded => StatusCode::OK, // Still return 200 for degraded
        HealthStatus::Unhealthy => StatusCode::SERVICE_UNAVAILABLE,
    };

    Ok(Json(serde_json::json!({
        "status": status,
        "timestamp": current_unix_time(),
    })))
}

/// Detailed health check with component information
async fn detailed_health(State(health): State<Arc<HealthManager>>) -> Json<SystemHealth> {
    Json(health.get_system_health())
}

/// Kubernetes liveness probe
async fn liveness_check() -> StatusCode {
    // Always return OK unless the process is completely broken
    StatusCode::OK
}

/// Kubernetes readiness probe
async fn readiness_check(State(health): State<Arc<HealthManager>>) -> StatusCode {
    let status = health.check_health().await;

    match status {
        HealthStatus::Healthy | HealthStatus::Degraded => StatusCode::OK,
        HealthStatus::Unhealthy => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
