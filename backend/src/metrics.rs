use metrics::{counter, describe_counter, describe_gauge, describe_histogram, gauge, histogram};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// Initialize all metric descriptions
pub fn init_metrics() {
    // WebSocket metrics
    describe_counter!(
        "websocket_messages_total",
        "Total WebSocket messages received"
    );
    describe_counter!("websocket_errors_total", "Total WebSocket errors");
    describe_gauge!("websocket_connections", "Current WebSocket connections");
    describe_histogram!(
        "websocket_message_latency",
        "WebSocket message processing latency"
    );

    // Trade metrics
    describe_counter!("trades_processed_total", "Total trades processed");
    describe_histogram!(
        "trade_processing_time",
        "Trade processing time in microseconds"
    );
    describe_gauge!("trade_buffer_size", "Current trade buffer size");
    describe_counter!("trades_stored_total", "Total trades stored to disk");

    // API metrics
    describe_counter!("api_requests_total", "Total API requests");
    describe_histogram!("api_request_duration", "API request duration");
    describe_counter!("api_errors_total", "Total API errors");

    // System metrics
    describe_gauge!("memory_usage_bytes", "Memory usage in bytes");
    describe_gauge!("cpu_usage_percent", "CPU usage percentage");
    describe_gauge!("disk_usage_bytes", "Disk usage for trade data");

    // Business metrics
    describe_gauge!("current_price", "Current BTC price");
    describe_gauge!("open_interest", "Current open interest");
    describe_gauge!("spot_pressure", "Current spot pressure");
    describe_gauge!("perp_imbalance", "Current perpetual imbalance");
    describe_histogram!("candle_completion_time", "Time to complete a candle");
}

/// System metrics collector
#[derive(Clone)]
pub struct MetricsCollector {
    start_time: Arc<RwLock<Instant>>,
    trade_counts: Arc<RwLock<HashMap<String, u64>>>,
}

impl MetricsCollector {
    pub fn new() -> Self {
        init_metrics();

        Self {
            start_time: Arc::new(RwLock::new(Instant::now())),
            trade_counts: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Record a WebSocket message
    pub fn record_ws_message(&self, stream_type: &str) {
        counter!("websocket_messages_total", "stream" => stream_type.to_string()).increment(1);
    }

    /// Record WebSocket error
    pub fn record_ws_error(&self, stream_type: &str, error: &str) {
        counter!(
            "websocket_errors_total",
            "stream" => stream_type.to_string(),
            "error" => error.to_string()
        )
        .increment(1);
    }

    /// Update connection count
    pub fn set_connection_count(&self, count: f64) {
        gauge!("websocket_connections").set(count);
    }

    /// Record trade processing
    pub fn record_trade(&self, trade_type: &str, processing_time_us: f64) {
        counter!(
            "trades_processed_total",
            "type" => trade_type.to_string()
        )
        .increment(1);

        histogram!(
            "trade_processing_time",
            "type" => trade_type.to_string()
        )
        .record(processing_time_us);

        // Update internal counter
        let mut counts = self.trade_counts.write();
        *counts.entry(trade_type.to_string()).or_insert(0) += 1;
    }

    /// Record API request
    pub fn record_api_request(&self, endpoint: &str, method: &str, duration_ms: f64, status: u16) {
        counter!(
            "api_requests_total",
            "endpoint" => endpoint.to_string(),
            "method" => method.to_string(),
            "status" => status.to_string()
        )
        .increment(1);

        histogram!(
            "api_request_duration",
            "endpoint" => endpoint.to_string(),
            "method" => method.to_string()
        )
        .record(duration_ms);

        if status >= 400 {
            counter!(
                "api_errors_total",
                "endpoint" => endpoint.to_string(),
                "status" => status.to_string()
            )
            .increment(1);
        }
    }

    /// Update business metrics
    pub fn update_business_metrics(
        &self,
        price: f64,
        open_interest: f64,
        spot_pressure: f64,
        perp_imbalance: f64,
    ) {
        gauge!("current_price").set(price);
        gauge!("open_interest").set(open_interest);
        gauge!("spot_pressure").set(spot_pressure);
        gauge!("perp_imbalance").set(perp_imbalance);
    }

    /// Update system metrics
    pub fn update_system_metrics(&self) {
        // Memory usage
        if let Ok(mem_info) = sys_info::mem_info() {
            let used = (mem_info.total - mem_info.free) * 1024; // Convert to bytes
            gauge!("memory_usage_bytes").set(used as f64);
        }

        // CPU usage (simplified - in production use a proper system monitor)
        if let Ok(loadavg) = sys_info::loadavg() {
            gauge!("cpu_usage_percent").set(loadavg.one * 100.0);
        }
    }

    /// Get uptime in seconds
    pub fn uptime_seconds(&self) -> u64 {
        self.start_time.read().elapsed().as_secs()
    }

    /// Get trade statistics
    pub fn trade_stats(&self) -> HashMap<String, u64> {
        self.trade_counts.read().clone()
    }
}

/// Performance timer for measuring operation latency
pub struct PerfTimer {
    start: Instant,
    name: String,
}

impl PerfTimer {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            start: Instant::now(),
            name: name.into(),
        }
    }

    pub fn elapsed_micros(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }

    pub fn record_histogram(&self, metric_name: &'static str) {
        histogram!(metric_name, "operation" => self.name.clone())
            .record(self.elapsed_micros() as f64);
    }
}

impl Drop for PerfTimer {
    fn drop(&mut self) {
        let elapsed = self.elapsed_micros();
        if elapsed > 1000 {
            // Log slow operations (> 1ms)
            tracing::debug!("{} took {}μs", self.name, elapsed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_metrics_collector() {
        let collector = MetricsCollector::new();

        // Record some trades
        collector.record_trade("spot", 100.0);
        collector.record_trade("perp", 150.0);
        collector.record_trade("spot", 120.0);

        // Check trade counts
        let stats = collector.trade_stats();
        assert_eq!(stats.get("spot"), Some(&2));
        assert_eq!(stats.get("perp"), Some(&1));

        // Test uptime - just verify it doesn't panic
        let _ = collector.uptime_seconds();
    }

    #[test]
    fn test_perf_timer() {
        let timer = PerfTimer::new("test_operation");
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(timer.elapsed_micros() >= 1000);
    }
}
