use metrics::{counter, describe_counter, describe_gauge, describe_histogram, gauge, histogram};
use parking_lot::RwLock;
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::fs;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;
#[cfg(any(not(target_os = "linux"), test))]
use sysinfo::System;

#[cfg(target_os = "linux")]
pub fn process_memory_bytes() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_rss_bytes(&status)
}

#[cfg(target_os = "linux")]
fn parse_vm_rss_bytes(status: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kibibytes = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(kibibytes.saturating_mul(1024))
}

#[cfg(not(target_os = "linux"))]
pub fn process_memory_bytes() -> Option<u64> {
    let pid = sysinfo::get_current_pid().ok()?;
    let mut system = System::new_all();
    let _ = system.refresh_process(pid);
    system.process(pid).map(sysinfo::Process::memory)
}

/// Initialize all metric descriptions
pub fn init_metrics() {
    // WebSocket metrics
    describe_counter!(
        "websocket_messages_total",
        "Total WebSocket messages received"
    );
    describe_counter!("websocket_errors_total", "Total WebSocket errors");
    describe_counter!(
        "market_events_ignored_total",
        "Exchange events intentionally ignored after classification"
    );
    describe_counter!(
        "data_gaps_detected_total",
        "Recoverable market-data gaps detected"
    );
    describe_counter!(
        "websocket_messages_dropped_total",
        "Total WebSocket messages dropped due to backpressure"
    );
    describe_counter!(
        "websocket_send_timeouts_total",
        "Total WebSocket send timeouts"
    );
    describe_counter!(
        "websocket_lag_disconnects_total",
        "Total WebSocket disconnects due to lag"
    );
    describe_counter!(
        "ingest_pipeline_drops_total",
        "Total trade events dropped due to ingest pipeline backpressure"
    );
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

    // Storage metrics
    describe_gauge!("storage_queue_depth", "Current storage writer queue depth");
    describe_gauge!(
        "storage_pending_trades",
        "Trades staged in the writer batch"
    );
    describe_gauge!(
        "storage_outstanding_trades",
        "Total trades queued or staged for persistence"
    );
    describe_gauge!("storage_queue_capacity", "Storage channel capacity");
    describe_gauge!(
        "storage_queue_utilization_ratio",
        "Storage channel utilization from zero to one"
    );
    describe_counter!(
        "storage_queue_drops_total",
        "Total trades dropped due to full storage queue"
    );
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
    describe_gauge!(
        "aggregate_venue_coverage",
        "Number of fresh exchange venues contributing to an aggregate market leg"
    );
    describe_gauge!(
        "aggregate_open_interest_btc",
        "Latest BTC-normalized open interest by venue and in aggregate"
    );
    describe_gauge!(
        "aggregate_open_interest_age_seconds",
        "Age in seconds of the latest open-interest observation by venue"
    );
    describe_gauge!(
        "aggregate_open_interest_fresh",
        "Whether each venue's latest open-interest observation is fresh"
    );
    describe_counter!(
        "aggregate_open_interest_updates_total",
        "Accepted and rejected open-interest observations by venue"
    );
    describe_gauge!("aggregate_spot_vwap", "Aggregate BTC spot VWAP in USDT");
    describe_gauge!(
        "aggregate_perpetual_price",
        "Open-interest-weighted aggregate BTC perpetual price in USDT"
    );
    describe_gauge!(
        "aggregate_premium_basis_points",
        "Aggregate BTC perpetual premium relative to spot in basis points"
    );
    describe_histogram!("candle_completion_time", "Time to complete a candle");
}

/// System metrics collector
#[derive(Clone)]
pub struct MetricsCollector {
    start_time: Arc<RwLock<Instant>>,
    trade_counts: Arc<RwLock<HashMap<String, u64>>>,
    cpu_usage_percent: Arc<RwLock<f64>>,
    buffer_size: Arc<AtomicUsize>,
    storage_size_bytes: Arc<AtomicU64>,
    cpu_tracker: Arc<RwLock<CpuUsageTracker>>,
}

impl Default for MetricsCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsCollector {
    pub fn new() -> Self {
        init_metrics();

        Self {
            start_time: Arc::new(RwLock::new(Instant::now())),
            trade_counts: Arc::new(RwLock::new(HashMap::new())),
            cpu_usage_percent: Arc::new(RwLock::new(0.0)),
            buffer_size: Arc::new(AtomicUsize::new(0)),
            storage_size_bytes: Arc::new(AtomicU64::new(0)),
            cpu_tracker: Arc::new(RwLock::new(CpuUsageTracker::new())),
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
                "method" => method.to_string(),
                "status" => status.to_string()
            )
            .increment(1);
        }
    }

    /// Update business metrics
    pub fn update_business_metrics(&self, price: f64, open_interest: f64) {
        gauge!("current_price").set(price);
        gauge!("open_interest").set(open_interest);
    }

    /// Update system metrics
    pub fn update_system_metrics(&self) {
        if let Some(used) = process_memory_bytes() {
            gauge!("memory_usage_bytes").set(used as f64);
        }

        // CPU usage from /proc/stat (Linux). Falls back to last value if unavailable.
        if let Some(cpu_usage) = self.cpu_tracker.write().sample() {
            gauge!("cpu_usage_percent").set(cpu_usage);
            *self.cpu_usage_percent.write() = cpu_usage;
        }
    }

    /// Store the latest trade buffer size.
    pub fn set_buffer_size(&self, size: usize) {
        self.buffer_size.store(size, Ordering::Relaxed);
        gauge!("trade_buffer_size").set(size as f64);
    }

    /// Store the latest on-disk storage size.
    pub fn set_storage_size_bytes(&self, bytes: u64) {
        self.storage_size_bytes.store(bytes, Ordering::Relaxed);
        gauge!("disk_usage_bytes").set(bytes as f64);
    }

    /// Get the latest CPU usage percent.
    pub fn cpu_usage_percent(&self) -> f64 {
        *self.cpu_usage_percent.read()
    }

    /// Get the latest trade buffer size.
    pub fn buffer_size(&self) -> usize {
        self.buffer_size.load(Ordering::Relaxed)
    }

    /// Get the latest storage size in bytes.
    pub fn storage_size_bytes(&self) -> u64 {
        self.storage_size_bytes.load(Ordering::Relaxed)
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

#[cfg(all(test, target_os = "linux"))]
mod process_memory_tests {
    use super::parse_vm_rss_bytes;

    #[test]
    fn parses_linux_resident_memory() {
        let status = "Name:\tbackend\nVmRSS:\t   2048 kB\n";
        assert_eq!(parse_vm_rss_bytes(status), Some(2 * 1024 * 1024));
    }
}

enum CpuSampler {
    #[cfg(target_os = "linux")]
    Procfs { last: Option<CpuSnapshot> },
    #[cfg(any(not(target_os = "linux"), test))]
    Sysinfo {
        system: Box<System>,
        warmed_up: bool,
    },
}

struct CpuUsageTracker {
    sampler: CpuSampler,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct CpuSnapshot {
    total: u64,
    idle: u64,
}

impl CpuUsageTracker {
    fn new() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self {
                sampler: CpuSampler::Procfs { last: None },
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let mut system = System::new();
            system.refresh_cpu();
            Self {
                sampler: CpuSampler::Sysinfo {
                    system: Box::new(system),
                    warmed_up: false,
                },
            }
        }
    }

    #[cfg(test)]
    fn new_sysinfo_for_tests() -> Self {
        let mut system = System::new();
        system.refresh_cpu();
        Self {
            sampler: CpuSampler::Sysinfo {
                system: Box::new(system),
                warmed_up: false,
            },
        }
    }

    fn sample(&mut self) -> Option<f64> {
        match &mut self.sampler {
            #[cfg(target_os = "linux")]
            CpuSampler::Procfs { last } => {
                let current = read_cpu_snapshot()?;
                if let Some(previous) = *last {
                    let total_delta = current.total.saturating_sub(previous.total);
                    if total_delta == 0 {
                        *last = Some(current);
                        return None;
                    }
                    let idle_delta = current.idle.saturating_sub(previous.idle);
                    let busy = total_delta.saturating_sub(idle_delta);
                    let usage = (busy as f64 / total_delta as f64) * 100.0;
                    *last = Some(current);
                    Some(usage)
                } else {
                    *last = Some(current);
                    None
                }
            }
            #[cfg(any(not(target_os = "linux"), test))]
            CpuSampler::Sysinfo { system, warmed_up } => {
                system.refresh_cpu();
                let usage = system.global_cpu_info().cpu_usage() as f64;
                if !*warmed_up {
                    *warmed_up = true;
                    return None;
                }
                Some(usage)
            }
        }
    }
}

#[cfg(test)]
mod metrics_audit_tests {
    use super::*;
    use metrics_exporter_prometheus::PrometheusBuilder;
    use std::sync::OnceLock;

    fn install_test_recorder() -> &'static metrics_exporter_prometheus::PrometheusHandle {
        static HANDLE: OnceLock<metrics_exporter_prometheus::PrometheusHandle> = OnceLock::new();
        HANDLE.get_or_init(|| {
            PrometheusBuilder::new()
                .install_recorder()
                .expect("failed to install Prometheus recorder")
        })
    }

    fn find_metric_value(rendered: &str, name: &str, labels: &[(&str, &str)]) -> Option<f64> {
        for line in rendered.lines() {
            if line.starts_with('#') || !line.starts_with(name) {
                continue;
            }
            if !labels.is_empty() {
                let mut matched = true;
                for (key, value) in labels {
                    let needle = format!(r#"{key}="{value}""#);
                    if !line.contains(&needle) {
                        matched = false;
                        break;
                    }
                }
                if !matched {
                    continue;
                }
            }

            let value_str = line.split_whitespace().last()?;
            if let Ok(value) = value_str.parse::<f64>() {
                return Some(value);
            }
        }
        None
    }

    #[test]
    fn test_metrics_audit_smoke() {
        let handle = install_test_recorder();
        let collector = MetricsCollector::new();

        let before = handle.render();
        let before_api = find_metric_value(
            &before,
            "api_requests_total",
            &[
                ("endpoint", "metrics_audit"),
                ("method", "TEST"),
                ("status", "500"),
            ],
        )
        .unwrap_or(0.0);
        let before_api_err = find_metric_value(
            &before,
            "api_errors_total",
            &[
                ("endpoint", "metrics_audit"),
                ("method", "TEST"),
                ("status", "500"),
            ],
        )
        .unwrap_or(0.0);

        collector.record_api_request("metrics_audit", "TEST", 12.0, 500);
        collector.record_trade("audit_trade", 42.0);
        collector.record_ws_message("audit_stream");
        collector.record_ws_error("audit_stream", "audit_error");
        collector.set_connection_count(7.0);
        collector.set_buffer_size(4242);
        collector.set_storage_size_bytes(1234);
        collector.update_business_metrics(101.0, 202.0);

        let after = handle.render();
        let after_api = find_metric_value(
            &after,
            "api_requests_total",
            &[
                ("endpoint", "metrics_audit"),
                ("method", "TEST"),
                ("status", "500"),
            ],
        )
        .unwrap_or(0.0);
        let after_api_err = find_metric_value(
            &after,
            "api_errors_total",
            &[
                ("endpoint", "metrics_audit"),
                ("method", "TEST"),
                ("status", "500"),
            ],
        )
        .unwrap_or(0.0);

        assert!(after_api >= before_api + 1.0);
        assert!(after_api_err >= before_api_err + 1.0);
        assert_eq!(
            find_metric_value(&after, "trade_buffer_size", &[]).unwrap_or(0.0),
            4242.0
        );
        assert_eq!(
            find_metric_value(&after, "disk_usage_bytes", &[]).unwrap_or(0.0),
            1234.0
        );
        assert_eq!(
            find_metric_value(&after, "websocket_connections", &[]).unwrap_or(0.0),
            7.0
        );
        assert_eq!(
            find_metric_value(&after, "current_price", &[]).unwrap_or(0.0),
            101.0
        );
        assert_eq!(
            find_metric_value(&after, "open_interest", &[]).unwrap_or(0.0),
            202.0
        );
        assert!(
            find_metric_value(
                &after,
                "websocket_messages_total",
                &[("stream", "audit_stream")]
            )
            .unwrap_or(0.0)
                >= 1.0
        );
        assert!(
            find_metric_value(
                &after,
                "websocket_errors_total",
                &[("stream", "audit_stream"), ("error", "audit_error")]
            )
            .unwrap_or(0.0)
                >= 1.0
        );
        assert!(
            find_metric_value(&after, "trades_processed_total", &[("type", "audit_trade")])
                .unwrap_or(0.0)
                >= 1.0
        );
    }
}

#[cfg(target_os = "linux")]
fn read_cpu_snapshot() -> Option<CpuSnapshot> {
    let contents = fs::read_to_string("/proc/stat").ok()?;
    let line = contents.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }

    let mut values = Vec::new();
    for part in parts {
        let value = part.parse::<u64>().ok()?;
        values.push(value);
    }

    if values.len() < 4 {
        return None;
    }

    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    let total: u64 = values.iter().sum();
    Some(CpuSnapshot { total, idle })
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
    fn test_cpu_usage_sampling() {
        let mut tracker = CpuUsageTracker::new();
        let _ = tracker.sample();
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Some(value) = tracker.sample() {
            assert!(value >= 0.0);
            assert!(value <= 100.0);
        }
    }

    #[test]
    fn test_cpu_usage_sysinfo_fallback() {
        let mut tracker = CpuUsageTracker::new_sysinfo_for_tests();
        let _ = tracker.sample();
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Some(value) = tracker.sample() {
            assert!(value >= 0.0);
            assert!(value <= 100.0);
        }
    }

    #[test]
    fn test_perf_timer() {
        let timer = PerfTimer::new("test_operation");
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(timer.elapsed_micros() >= 1000);
    }
}
