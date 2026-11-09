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
    api::websocket::run_ws_server,
    config::{self, Config},
    error::{self, Result},
    health::HealthStatus,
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
            .with_timer(super::logging::UtcMillis)
            .with_ansi(false)
            .json()
            .with_target(true)
            .with_thread_ids(true)
            .boxed(),
        config::LogFormat::Pretty => tracing_subscriber::fmt::layer()
            .with_timer(super::logging::UtcMillis)
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .pretty()
            .with_target(true)
            .with_thread_ids(true)
            .boxed(),
        config::LogFormat::Compact => tracing_subscriber::fmt::layer()
            .with_timer(super::logging::UtcMillis)
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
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
    let mut config = Config::load(&config_path())?;
    super::cli::collection_overrides(&mut config, &std::env::args().skip(1).collect::<Vec<_>>())?;

    // Initialize logging
    init_logging(&config);

    tracing::info!(
        event = "runtime.started",
        version = env!("CARGO_PKG_VERSION"),
        "trading backend starting"
    );
    tracing::info!(
        host = %config.server.host,
        api_port = config.server.port,
        websocket_port = config.server.ws_port,
        data_dir = %config.storage.data_dir.display(),
        "Configuration loaded"
    );

    tracing::debug!(
        event = "runtime.settings",
        memory_alert_mib = config.performance.memory_limit_mb,
        channel_capacity = config.performance.channel_buffer_size,
        storage_batch_size = config.storage.buffer_size,
        storage_flush_secs = config.storage.flush_interval_secs,
        health_check_secs = config.monitoring.health_check_interval_secs,
        metrics_enabled = config.monitoring.metrics_enabled,
        "runtime settings loaded"
    );

    // Initialize metrics
    let metrics_handle = init_metrics(&config)?;
    let lifecycle = TaskSupervisor::new();
    super::monitoring::start_process_memory_monitor(config.performance.memory_limit_mb, &lifecycle);
    let history_scheduler = if config.collection.mode == config::CollectionMode::Service {
        crate::history::scheduler::HistoryScheduler::service(config.collection.instruments.clone())
    } else {
        crate::history::scheduler::HistoryScheduler::new()
    };
    let markets = super::registry::MarketRegistry::new(
        config.clone(),
        lifecycle.clone(),
        metrics_handle.clone(),
        history_scheduler.clone(),
    );
    lifecycle.graceful_service(
        "selected-market collection",
        super::collection::run(
            markets.clone(),
            history_scheduler.clone(),
            lifecycle.clone(),
            config.collection.clone(),
        ),
    );
    let app_state = crate::api::websocket::MarketStates {
        default_symbol: config.binance.symbol.clone(),
        markets: markets.clone(),
        history_scheduler,
        shutdown_rx: lifecycle.subscribe(),
    };

    // Start metrics server if enabled
    if let Some(handle) = metrics_handle.clone() {
        let host = config.server.host.clone();
        let port = config.monitoring.metrics_port;
        let token = config.security.metrics_token.clone();
        let shutdown_rx = lifecycle.subscribe();
        let tls = config.security.tls_paths();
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
        let server_config = config.server.clone();
        let tls = config.security.tls_paths();
        let shutdown_rx = lifecycle.subscribe();
        let http_markets = markets.clone();
        let handle = tokio::spawn(async move {
            use tower_http::services::{ServeDir, ServeFile};
            let mut app = http_markets.http_routes();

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
    let ws_host = config.server.host.clone();
    let ws_port = config.server.ws_port;
    let ws_tls = config.security.tls_paths();
    let handle = tokio::spawn(run_ws_server(app_state.clone(), ws_host, ws_port, ws_tls));
    lifecycle.register("frontend WebSocket server", handle);

    // Keep the main task running until an interactive or service-manager shutdown request.
    let mut shutdown = lifecycle.subscribe();
    let signal_result = tokio::select! {
        result = wait_for_shutdown_signal() => result,
        () = super::lifecycle::wait_for_shutdown(&mut shutdown) => Ok(()),
    };
    tracing::info!(event = "runtime.stopping", "trading backend shutting down");
    lifecycle.trigger();
    lifecycle
        .join()
        .await
        .map_err(|error| error::TradingError::SystemError(error.into()))?;
    let mut save_error = None;
    for ready in markets.initialized() {
        crate::ingestion::live::publish_trade_minutes(
            &ready.market,
            crate::domain::time::current_unix_time(),
        )
        .await;
        let app = &ready.app;
        if let Err(error) = lifecycle
            .finish_write(
                "final minute checkpoint",
                ready.persistence.save(&ready.market.state),
            )
            .await
            .map_err(|error| error::TradingError::SystemError(error.into()))?
        {
            tracing::error!(symbol = %app.config.binance.symbol, %error, "failed to persist final market state");
            save_error = Some(error);
        }
        for storage in [&app.storage, &app.futures_storage] {
            let storage = storage.clone();
            let flushed = lifecycle
                .finish_write("final raw-trade flush", async move {
                    tokio::task::spawn_blocking(move || storage.blocking_lock().flush())
                        .await
                        .map_err(|error| error::TradingError::SystemError(error.to_string()))?
                })
                .await
                .map_err(|error| error::TradingError::SystemError(error.into()))?;
            if let Err(error) = flushed {
                tracing::warn!(symbol = %app.config.binance.symbol, %error, "failed to flush trade storage");
                save_error = Some(error);
            }
        }
    }
    if let Some(error) = save_error {
        return Err(error);
    }
    signal_result?;
    if lifecycle.failed() {
        return Err(error::TradingError::SystemError(
            "application worker failed".into(),
        ));
    }
    Ok(())
}

pub(super) async fn start_market(
    app: &AppContext,
    lifecycle: &TaskSupervisor,
    metrics_handle: Option<PrometheusHandle>,
    history_scheduler: crate::history::scheduler::HistoryScheduler,
) -> Result<(
    Arc<super::market::MarketContext>,
    Arc<super::persistence::Persistence>,
)> {
    app.spot_fetcher
        .restrict_history_to(history_scheduler.clone());
    app.futures_fetcher
        .restrict_history_to(history_scheduler.clone());
    let market = app.market_context(lifecycle);
    let restored = crate::history::bootstrap::restore_local(&market).await?;
    tracing::info!(symbol = %app.config.binance.symbol, restored, "restored locally saved market history");
    let storage_dir = {
        let storage = app.storage.lock().await;
        storage.data_dir()
    };
    let initial_storage_bytes = DataStorage::dir_size_bytes(&storage_dir);
    app.metrics.set_storage_size_bytes(initial_storage_bytes);

    lifecycle.graceful_service(
        "feature publisher",
        crate::features::run(market.clone(), storage_dir.clone()),
    );
    super::monitoring::start(app, lifecycle);

    let persistence = Arc::new(super::persistence::Persistence::new(
        storage_dir.clone(),
        app.config.trading.candle_interval_secs,
    ));

    // Start metrics update background task
    {
        let metrics = app.metrics.clone();
        let metrics_handle = metrics_handle.clone();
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
                match persistence.save(&market.state).await {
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
        lifecycle.register_writer("persistence and metrics", handle);
    }

    let history = crate::history::backfill::run(market.clone(), history_scheduler);
    if market
        .daily_reconciliation_settings
        .indicator_backfill_enabled
    {
        lifecycle.service("indicator backfill", history);
    } else {
        lifecycle.spawn("remote price history", history);
    }

    Ok((market, persistence))
}
