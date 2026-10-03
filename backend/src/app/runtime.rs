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

use super::lifecycle::TaskSupervisor;
use super::state::AppContext;
use crate::api::server::{run_metrics_server, serve_with_optional_tls};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

use crate::{
    api::websocket::{run_ws_server, AppState},
    api::{admin, http as router},
    config::{self, Config},
    error::{self, Result},
    exchanges::binance::start_binance_stream,
    health::{self, HealthStatus},
    ingestion::live::start_aggregate_streams,
    metrics::MetricsCollector,
    storage::DataStorage,
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, Layer};

/// Initialize logging
pub(super) fn init_logging(config: &Config) {
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&config.monitoring.log_level));

    let fmt_layer = match config.monitoring.log_format {
        config::LogFormat::Json => tracing_subscriber::fmt::layer()
            .json()
            .with_target(true)
            .with_thread_ids(true)
            .boxed(),
        config::LogFormat::Pretty => tracing_subscriber::fmt::layer()
            .pretty()
            .with_target(true)
            .with_thread_ids(true)
            .boxed(),
        config::LogFormat::Compact => tracing_subscriber::fmt::layer()
            .compact()
            .with_target(false)
            .with_thread_ids(false)
            .boxed(),
    };

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .init();
}

pub(super) fn config_path() -> String {
    if let Ok(path) = std::env::var("CONFIG_PATH") {
        return path;
    }

    if std::path::Path::new("config.toml").is_file() {
        return "config.toml".to_string();
    }

    format!("{}/config.toml", env!("CARGO_MANIFEST_DIR"))
}

pub(super) use crate::domain::time::current_unix_time as current_unix_time_ms;

#[cfg(unix)]
async fn wait_for_shutdown_signal() -> Result<()> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => {}
    }
    Ok(())
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() -> Result<()> {
    tokio::signal::ctrl_c().await?;
    Ok(())
}

/// Initialize Prometheus metrics recorder.
pub(super) fn init_metrics(config: &Config) -> Result<Option<PrometheusHandle>> {
    if !config.monitoring.metrics_enabled {
        return Ok(None);
    }

    let handle = PrometheusBuilder::new()
        .install_recorder()
        .map_err(|error| {
            error::TradingError::MetricsError(format!(
                "Failed to install Prometheus recorder: {error}"
            ))
        })?;

    Ok(Some(handle))
}

pub(super) fn shutdown_triggered(shutdown_rx: &watch::Receiver<bool>) -> bool {
    *shutdown_rx.borrow()
}

// This is the process composition root; keeping startup order visible is more useful than
// fragmenting it solely to satisfy a line-count heuristic.
#[allow(clippy::too_many_lines)]
/// Start the service and drain its workers before the final save.
pub async fn run() -> Result<()> {
    if super::cli::handle().await? {
        return Ok(());
    }

    // Load configuration
    let config = Config::load(&config_path())?;

    // Initialize logging
    init_logging(&config);

    tracing::info!("Starting trading backend v{}", env!("CARGO_PKG_VERSION"));
    tracing::info!(
        host = %config.server.host,
        api_port = config.server.port,
        websocket_port = config.server.ws_port,
        data_dir = %config.storage.data_dir.display(),
        "Configuration loaded"
    );

    // Show startup diagnostics
    tracing::info!("System Diagnostics:");
    tracing::info!(
        "  - Memory alert threshold: {} MB",
        config.performance.memory_limit_mb
    );
    tracing::info!(
        "  - Channel buffer size: {}",
        config.performance.channel_buffer_size
    );
    tracing::info!(
        "  - Health check interval: {} seconds",
        config.monitoring.health_check_interval_secs
    );
    tracing::info!("  - Metrics enabled: {}", config.monitoring.metrics_enabled);

    // Initialize metrics
    let metrics_handle = init_metrics(&config)?;
    let metrics_collector = Arc::new(MetricsCollector::new());
    let lifecycle = TaskSupervisor::new();
    let app = AppContext::new(config, metrics_collector.clone())?;

    // Check initial rate limiter state
    tracing::info!("Rate Limiter initialized with Binance API limits");
    let rate_metrics = app.rate_limiter.get_metrics();
    for (endpoint, current, remaining) in rate_metrics {
        tracing::debug!(
            "  Rate limit [{}]: {} used, {} remaining",
            endpoint,
            current,
            remaining
        );
    }

    let market = app.market_context(&lifecycle);

    let restored = crate::history::bootstrap::restore_local(&market).await?;
    tracing::info!(restored, "restored locally saved market history");

    // Create application state
    let app_state = AppState {
        symbol: app.config.binance.symbol.clone(),
        buffer: app.buffer.clone(),
        tx: app.live_tx.clone(),
        open_interest_profile: app.open_interest_profile.clone(),
        shutdown_rx: lifecycle.subscribe(),
        max_lag_events: app.config.server.ws_lag_disconnect_threshold,
    };
    let storage_dir = {
        let storage = app.storage.lock().await;
        storage.data_dir()
    };
    let initial_storage_bytes = DataStorage::dir_size_bytes(&storage_dir);
    app.metrics.set_storage_size_bytes(initial_storage_bytes);

    super::monitoring::start(&app, &lifecycle);

    let persistence = Arc::new(super::persistence::Persistence::new(
        storage_dir.clone(),
        app.config.trading.candle_interval_secs,
    ));

    // Start metrics update background task
    {
        let metrics = app.metrics.clone();
        let metrics_handle = metrics_handle.clone();
        let storage_dir = storage_dir.clone();
        let persistence = persistence.clone();
        let market = market.clone();
        let health = app.health_manager.clone();
        let mut shutdown_rx = lifecycle.subscribe();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10));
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

                metrics.update_system_metrics();
                let storage_bytes = DataStorage::dir_size_bytes(&storage_dir);
                metrics.set_storage_size_bytes(storage_bytes);
                match persistence.save(&market).await {
                    Ok(()) => health.update_component(
                        "indicator_persistence",
                        HealthStatus::Healthy,
                        None,
                    ),
                    Err(error) => {
                        tracing::warn!(%error, "failed to persist market state");
                        health.update_component(
                            "indicator_persistence",
                            HealthStatus::Unhealthy,
                            Some(error.to_string()),
                        );
                    }
                }
                if let Some(handle) = &metrics_handle {
                    handle.run_upkeep();
                }
            }
        });
        lifecycle.register("persistence and metrics", handle);
    }

    // Start metrics server if enabled
    if let Some(handle) = metrics_handle.clone() {
        let host = app.config.server.host.clone();
        let port = app.config.monitoring.metrics_port;
        let token = app.config.security.metrics_token.clone();
        let shutdown_rx = lifecycle.subscribe();
        let tls = app.config.security.tls_paths();
        let handle = tokio::spawn(run_metrics_server(
            handle,
            host,
            port,
            token,
            shutdown_rx,
            tls,
        ));
        lifecycle.register("metrics HTTP server", handle);
    }

    // Start HTTP API server with health and admin endpoints
    {
        let health_manager = app.health_manager.clone();
        let server_config = app.config.server.clone();
        let admin_token = app.config.security.admin_token.clone();
        let tls = app.config.security.tls_paths();
        let metrics_collector = app.metrics.clone();
        let storage = app.storage.clone();
        let shutdown_rx = lifecycle.subscribe();

        let handle = tokio::spawn(async move {
            use axum::Router;
            use tower_http::services::{ServeDir, ServeFile};

            let mut app = Router::new()
                .nest(
                    "/api",
                    router::create_api_router_with_metrics(metrics_collector, storage.clone()),
                )
                .merge(health::health_routes(health_manager))
                .nest("/admin", admin::admin_routes(storage, admin_token));

            if let Some(frontend_dir) = server_config.frontend_dir.as_ref() {
                let index = frontend_dir.join("index.html");
                if index.is_file() {
                    tracing::info!(
                        directory = %frontend_dir.display(),
                        "Serving compiled dashboard"
                    );
                    app = app.fallback_service(
                        ServeDir::new(frontend_dir).not_found_service(ServeFile::new(index)),
                    );
                } else {
                    tracing::warn!(
                        directory = %frontend_dir.display(),
                        "Compiled dashboard directory has no index.html; API will start without the dashboard"
                    );
                }
            }

            serve_with_optional_tls(
                app,
                server_config.host,
                server_config.port,
                tls,
                shutdown_rx,
                "API server",
                "/",
            )
            .await;
        });
        lifecycle.register("API HTTP server", handle);
    }

    // Start WebSocket server for frontend
    let ws_host = app.config.server.host.clone();
    let ws_port = app.config.server.ws_port;
    let ws_tls = app.config.security.tls_paths();
    let handle = tokio::spawn(run_ws_server(app_state.clone(), ws_host, ws_port, ws_tls));
    lifecycle.register("frontend WebSocket server", handle);

    lifecycle.register(
        "Binance streams",
        tokio::spawn(start_binance_stream(market.clone())),
    );

    let aggregate_ctx = market.clone();
    let handle = tokio::spawn(async move {
        start_aggregate_streams(aggregate_ctx).await;
    });
    lifecycle.register("aggregate streams", handle);

    lifecycle.spawn(
        "remote price history",
        crate::history::bootstrap::fetch_remote(market.clone()),
    );
    if market
        .daily_reconciliation_settings
        .indicator_backfill_enabled
    {
        lifecycle.service(
            "indicator backfill",
            crate::history::backfill::run(market.clone()),
        );
    }

    // Keep the main task running until an interactive or service-manager shutdown request.
    let mut shutdown = lifecycle.subscribe();
    let signal_result = tokio::select! {
        result = wait_for_shutdown_signal() => result,
        () = super::lifecycle::wait_for_shutdown(&mut shutdown) => Ok(()),
    };
    tracing::info!("Shutting down gracefully...");
    lifecycle.trigger();
    lifecycle.join().await;
    let saved = persistence.save(&market).await;
    if let Err(error) = &saved {
        tracing::error!(%error, "failed to persist final market state");
    }
    {
        let storage = app.storage.lock().await;
        if let Err(err) = storage.flush() {
            tracing::warn!("Failed to flush trade storage: {}", err);
        }
    }
    {
        let futures_storage = app.futures_storage.lock().await;
        if let Err(err) = futures_storage.flush() {
            tracing::warn!("Failed to flush futures-trade storage: {}", err);
        }
    }
    saved?;
    signal_result?;
    if lifecycle.failed() {
        return Err(error::TradingError::SystemError(
            "application worker failed".into(),
        ));
    }
    Ok(())
}
