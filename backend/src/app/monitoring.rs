#![warn(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::cargo,
    rust_2018_idioms,
    missing_docs,
    missing_debug_implementations,
    trivial_numeric_casts,
    unused_extern_crates,
    unused_import_braces,
    unused_qualifications,
    unused_results
)]
#![allow(
    clippy::module_name_repetitions,
    clippy::must_use_candidate,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    // Cargo's dependency graph legitimately contains parallel major versions from the web,
    // TLS, benchmarking, and cross-platform stacks. This lint cannot distinguish those from
    // actionable direct-dependency duplication.
    clippy::multiple_crate_versions
)]

//! Process resources, raw-storage health, and memory alerts.
use super::lifecycle::TaskSupervisor;
use super::state::AppContext;
use std::time::Duration;

use crate::{health::HealthStatus, metrics::process_memory_bytes};

use super::runtime::shutdown_triggered;
// Keep the resource samples and their health decisions together in the monitoring loops.
#[allow(clippy::too_many_lines)]
pub(super) fn start(app: &AppContext, lifecycle: &TaskSupervisor) {
    // Start health check background task
    {
        let health_manager = app.health_manager.clone();
        let check_interval = app.config.monitoring.health_check_interval_secs;
        let storage = app.storage.clone();
        let metrics_collector = app.metrics.clone();
        let buffer = app.buffer.clone();
        let flush_interval_secs = app.config.storage.flush_interval_secs;
        let mut shutdown_rx = lifecycle.subscribe();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(check_interval));
            loop {
                tokio::select! {
                    result = shutdown_rx.changed() => {
                        if result.is_err() || shutdown_triggered(&shutdown_rx) {
                            break;
                        }
                    }
                    _ = interval.tick() => {}
                }

                if shutdown_triggered(&shutdown_rx) {
                    break;
                }

                let status = health_manager.check_health().await;
                let system_health = health_manager.get_system_health();

                let (
                    storage_error,
                    outstanding_trades,
                    channel_depth,
                    pending_trades,
                    queue_capacity,
                    max_outstanding_trades,
                    dropped_trades,
                    write_errors,
                    last_flush_time,
                ) = {
                    let storage = storage.lock().await;
                    let storage_stats = storage.stats();
                    (
                        storage.last_error(),
                        storage_stats
                            .current_buffer_size
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .current_channel_depth
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .current_pending_size
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .queue_capacity
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .max_outstanding_trades
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .total_dropped_trades
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .total_write_errors
                            .load(std::sync::atomic::Ordering::Relaxed),
                        storage_stats
                            .last_flush_time
                            .load(std::sync::atomic::Ordering::Relaxed),
                    )
                };
                let storage_bytes = metrics_collector.storage_size_bytes();
                let now_ms = u64::try_from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis(),
                )
                .unwrap_or(u64::MAX);
                let lag_threshold_ms = flush_interval_secs.saturating_mul(2).saturating_mul(1000);
                let last_flush_age_ms = now_ms.saturating_sub(last_flush_time);
                let storage_lagging = outstanding_trades > 0
                    && (last_flush_time == 0 || last_flush_age_ms > lag_threshold_ms);
                let channel_utilization = if queue_capacity == 0 {
                    0.0
                } else {
                    let depth = u32::try_from(channel_depth).unwrap_or(u32::MAX);
                    let capacity = u32::try_from(queue_capacity).unwrap_or(u32::MAX);
                    f64::from(depth) / f64::from(capacity)
                };
                let storage_metrics = serde_json::json!({
                    "outstanding_trades": outstanding_trades,
                    "channel_depth": channel_depth,
                    "pending_trades": pending_trades,
                    "queue_capacity": queue_capacity,
                    "channel_utilization": channel_utilization,
                    "max_outstanding_trades": max_outstanding_trades,
                    "total_dropped_trades": dropped_trades,
                    "total_write_errors": write_errors,
                    "storage_bytes": storage_bytes,
                    "last_flush_time": last_flush_time,
                    "last_flush_age_ms": last_flush_age_ms,
                });

                let buffer_len = {
                    let buffer = buffer.lock().await;
                    buffer.len()
                };
                metrics_collector.set_buffer_size(buffer_len);

                if let Some(error) = storage_error {
                    health_manager.update_component_with_metrics(
                        "storage_writer",
                        HealthStatus::Unhealthy,
                        Some(error),
                        Some(storage_metrics),
                    );
                } else if storage_lagging {
                    health_manager.update_component_with_metrics(
                        "storage_writer",
                        HealthStatus::Unhealthy,
                        Some(format!(
                            "writer lagging: outstanding_trades={outstanding_trades}, \
                             last_flush_age_ms={last_flush_age_ms}, threshold_ms={lag_threshold_ms}"
                        )),
                        Some(storage_metrics),
                    );
                } else {
                    health_manager.update_component_with_metrics(
                        "storage_writer",
                        HealthStatus::Healthy,
                        None,
                        Some(storage_metrics),
                    );
                }

                // Log comprehensive health information
                tracing::debug!(
                    "Health check: {:?}, Uptime: {}s, Memory: {:.1}MB, Components: {}",
                    status,
                    system_health.uptime_seconds,
                    system_health.memory_usage_mb,
                    system_health.components.len()
                );
            }
        });
        lifecycle.register("application service", handle);
    }
}

/// One process-wide RSS monitor, regardless of the number of markets.
pub(super) fn start_process_memory_monitor(memory_limit_mb: usize, lifecycle: &TaskSupervisor) {
    // Monitor process memory without discarding authoritative market history.
    {
        let mut shutdown_rx = lifecycle.subscribe();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            let mut limit_warning_active = false;
            loop {
                tokio::select! {
                    result = shutdown_rx.changed() => {
                        if result.is_err() || shutdown_triggered(&shutdown_rx) {
                            break;
                        }
                    }
                    _ = interval.tick() => {}
                }

                if shutdown_triggered(&shutdown_rx) {
                    break;
                }

                if let Some(used_bytes) = process_memory_bytes() {
                    let memory_limit_bytes = u64::try_from(memory_limit_mb)
                        .unwrap_or(u64::MAX)
                        .saturating_mul(1_048_576);
                    if used_bytes > memory_limit_bytes {
                        if !limit_warning_active {
                            let used_mib = used_bytes / 1_048_576;
                            tracing::warn!(
                                "Process RSS ({used_mib} MiB) exceeds configured alert threshold \
                                 ({memory_limit_mb} MiB); retaining authoritative chart history"
                            );
                            limit_warning_active = true;
                        }
                    } else if used_bytes < memory_limit_bytes.saturating_mul(9) / 10 {
                        // Hysteresis allows one new warning after memory has genuinely recovered.
                        limit_warning_active = false;
                    }
                }
            }
        });
        lifecycle.register("application service", handle);
    }
}
