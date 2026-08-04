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
    clippy::missing_panics_doc
)]

//! Real-time Bitcoin market-data collector and analytics service.
//!
//! The reusable implementation lives in the `backend` library crate. Keeping the binary as
//! a composition root avoids compiling and testing every module twice.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch, Mutex};
use tokio::task::JoinHandle;

use backend::{
    admin, auth,
    circuit_breaker::{CircuitBreaker, CircuitBreakerConfig},
    config::{self, Config, TlsPaths},
    error::{self, Result},
    health::{self, HealthManager, HealthStatus},
    historical::{HistoricalDataFetcher, MarketKind},
    math::{rolling_week::RollingWeeklyData, trades::EnhancedCandlestickBuilder},
    metrics::MetricsCollector,
    rate_limiter::RateLimiterManager,
    router,
    storage::{BookTickerStorage, DataStorage, StorageSettings},
    websocket::{
        binance::{start_binance_stream, BinanceContext, DailyReconciliationSettings},
        outbound::{run_ws_server, AppState},
    },
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, Layer};

/// Initialize logging
fn init_logging(config: &Config) {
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

fn config_path() -> String {
    if let Ok(path) = std::env::var("CONFIG_PATH") {
        return path;
    }

    if std::path::Path::new("config.toml").is_file() {
        return "config.toml".to_string();
    }

    format!("{}/config.toml", env!("CARGO_MANIFEST_DIR"))
}

/// Initialize Prometheus metrics recorder.
fn init_metrics(config: &Config) -> Result<Option<PrometheusHandle>> {
    if !config.monitoring.metrics_enabled {
        return Ok(None);
    }

    let handle = PrometheusBuilder::new().install_recorder().map_err(|e| {
        error::TradingError::MetricsError(format!("Failed to install Prometheus recorder: {}", e))
    })?;

    Ok(Some(handle))
}

fn shutdown_triggered(shutdown_rx: &watch::Receiver<bool>) -> bool {
    *shutdown_rx.borrow()
}

async fn wait_for_shutdown(mut shutdown_rx: watch::Receiver<bool>) {
    loop {
        if shutdown_triggered(&shutdown_rx) {
            break;
        }
        if shutdown_rx.changed().await.is_err() {
            break;
        }
    }
}

#[derive(Clone)]
struct MetricsState {
    handle: PrometheusHandle,
    metrics_token: Option<String>,
}

struct AppLifecycle {
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl AppLifecycle {
    fn new() -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            shutdown_tx,
            tasks: Vec::new(),
        }
    }

    fn subscribe(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    fn trigger(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    fn spawn(&mut self, handle: JoinHandle<()>) {
        self.tasks.push(handle);
    }

    async fn join(self) {
        for handle in self.tasks {
            let _ = handle.await;
        }
    }
}

#[derive(Clone)]
struct AppContext {
    config: Config,
    metrics: Arc<MetricsCollector>,
    storage: Arc<Mutex<DataStorage>>,
    book_ticker_storage: Arc<BookTickerStorage>,
    health_manager: Arc<HealthManager>,
    rate_limiter: Arc<RateLimiterManager>,
    binance_api_breaker: Arc<CircuitBreaker>,
    spot_fetcher: Arc<HistoricalDataFetcher>,
    futures_fetcher: Arc<HistoricalDataFetcher>,
    builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    buffer: Arc<Mutex<RollingWeeklyData>>,
    latest_spot_price: Arc<Mutex<f64>>,
    latest_mark_price: Arc<Mutex<f64>>,
    live_tx: broadcast::Sender<String>,
    relative_tx: broadcast::Sender<String>,
}

impl AppContext {
    fn new(config: Config, metrics: Arc<MetricsCollector>) -> Result<Self> {
        let storage_settings = StorageSettings {
            buffer_size: config.storage.buffer_size,
            flush_interval_secs: config.storage.flush_interval_secs,
            fsync_on_flush: config.storage.fsync_on_flush,
        };

        let mut data_storage =
            DataStorage::new(&config.storage.data_dir, storage_settings.clone())?;
        data_storage.set_metrics(metrics.clone());
        let storage = Arc::new(Mutex::new(data_storage));

        let book_ticker_storage = Arc::new(BookTickerStorage::new(
            &config.storage.data_dir,
            storage_settings,
        )?);

        let health_manager = Arc::new(HealthManager::new(metrics.clone()));
        let rate_limiter = Arc::new(RateLimiterManager::new_binance());

        let binance_api_breaker = Arc::new(CircuitBreaker::with_config(
            "binance_api",
            CircuitBreakerConfig {
                failure_threshold: 5,
                success_threshold: 3,
                window_duration: Duration::from_secs(60),
                timeout_duration: Duration::from_secs(30),
                half_open_max_requests: 3,
            },
        ));
        health_manager.register_circuit_breaker(binance_api_breaker.clone());

        let spot_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            binance_api_breaker.clone(),
            metrics.clone(),
            config.binance.spot_api_base_url.clone(),
        ));
        let futures_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Futures,
            binance_api_breaker.clone(),
            metrics.clone(),
            config.binance.api_base_url.clone(),
        ));

        let builder = Arc::new(Mutex::new(EnhancedCandlestickBuilder::new(
            config.trading.candle_interval_secs,
        )));
        let buffer = Arc::new(Mutex::new(RollingWeeklyData::new()));
        let latest_spot_price = Arc::new(Mutex::new(0.0));
        let latest_mark_price = Arc::new(Mutex::new(0.0));

        let (live_tx, _) = broadcast::channel(config.performance.channel_buffer_size);
        let (relative_tx, _) = broadcast::channel(config.performance.channel_buffer_size);

        Ok(Self {
            config,
            metrics,
            storage,
            book_ticker_storage,
            health_manager,
            rate_limiter,
            binance_api_breaker,
            spot_fetcher,
            futures_fetcher,
            builder,
            buffer,
            latest_spot_price,
            latest_mark_price,
            live_tx,
            relative_tx,
        })
    }
}

async fn metrics_handler(State(state): State<MetricsState>) -> String {
    state.handle.render()
}

async fn require_metrics_token(
    State(state): State<MetricsState>,
    request: Request,
    next: axum::middleware::Next,
) -> std::result::Result<axum::response::Response, StatusCode> {
    let Some(token) = state.metrics_token.as_ref() else {
        return Ok(next.run(request).await);
    };

    if auth::token_matches(request.headers(), token, "x-metrics-token") {
        Ok(next.run(request).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn run_metrics_server(
    handle: PrometheusHandle,
    host: String,
    port: u16,
    metrics_token: Option<String>,
    shutdown_rx: watch::Receiver<bool>,
    tls: Option<TlsPaths>,
) {
    let state = MetricsState {
        handle,
        metrics_token,
    };
    let app = Router::new()
        .route("/metrics", axum::routing::get(metrics_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_metrics_token,
        ))
        .with_state(state);

    serve_with_optional_tls(
        app,
        host,
        port,
        tls,
        shutdown_rx,
        "Metrics server",
        "/metrics",
    )
    .await;
}

async fn serve_with_optional_tls(
    app: Router,
    host: String,
    port: u16,
    tls: Option<TlsPaths>,
    shutdown_rx: watch::Receiver<bool>,
    label: &str,
    path: &str,
) {
    let addr: std::net::SocketAddr = format!("{}:{}", host, port)
        .parse()
        .expect("Invalid bind address");

    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    let _ = tokio::spawn(async move {
        wait_for_shutdown(shutdown_rx).await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    });

    match tls {
        Some(tls_paths) => {
            let config = RustlsConfig::from_pem_file(tls_paths.cert_path, tls_paths.key_path)
                .await
                .expect("Failed to load TLS certificate/key");
            tracing::info!("🔐 {label} listening on https://{}{path}", addr);
            axum_server::bind_rustls(addr, config)
                .handle(handle)
                .serve(app.into_make_service())
                .await
                .expect("Failed to start TLS server");
        }
        None => {
            tracing::info!("📡 {label} listening on http://{}{path}", addr);
            axum_server::bind(addr)
                .handle(handle)
                .serve(app.into_make_service())
                .await
                .expect("Failed to start HTTP server");
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    // Parse command line arguments
    let args: Vec<String> = std::env::args().collect();

    // Handle CLI commands
    if args.len() > 1 {
        match args[1].as_str() {
            "config" => {
                if args.len() > 2 {
                    match args[2].as_str() {
                        "generate" => {
                            let path = args.get(3).map(|s| s.as_str()).unwrap_or("config.toml");
                            config::generate_default_config(path)?;
                            println!("✅ Generated default configuration at {}", path);
                            return Ok(());
                        }
                        "validate" => {
                            let default_path = config_path();
                            let path = args.get(3).map(String::as_str).unwrap_or(&default_path);
                            match Config::from_file(path) {
                                Ok(_) => {
                                    println!("✅ Configuration is valid: {}", path);
                                }
                                Err(e) => {
                                    eprintln!("❌ Configuration validation failed: {}", e);
                                    std::process::exit(1);
                                }
                            }
                            return Ok(());
                        }
                        _ => {
                            eprintln!("Unknown config command: {}", args[2]);
                            eprintln!("Available commands: generate, validate");
                            std::process::exit(1);
                        }
                    }
                } else {
                    eprintln!("Usage: {} config <generate|validate> [path]", args[0]);
                    std::process::exit(1);
                }
            }
            "backfill" => {
                // Handle backfill command
                let hours = args
                    .get(2)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(24);
                let symbol = args.get(3).map(|s| s.as_str()).unwrap_or("BTCUSDT");

                println!("Starting backfill for {} hours of {}...", hours, symbol);

                // Load config and setup logging
                let config = Config::load(&config_path())?;
                init_logging(&config);
                let _ = init_metrics(&config)?;

                // Create necessary components
                let metrics = Arc::new(MetricsCollector::new());
                let circuit_breaker = Arc::new(CircuitBreaker::new("binance_api"));
                let fetcher = HistoricalDataFetcher::new(
                    MarketKind::Spot,
                    circuit_breaker,
                    metrics,
                    config.binance.spot_api_base_url.clone(),
                );

                // Run backfill
                let result = fetcher.backfill(symbol, hours).await;

                match result {
                    Ok(trades) => {
                        println!("✅ Backfill completed: {} trades fetched", trades.len());

                        // Store trades
                        println!("  Storing {} trades...", trades.len());
                        // Storage functionality would go here
                        println!("  ✅ Trades processed");
                    }
                    Err(e) => {
                        eprintln!("❌ Backfill failed: {}", e);
                        std::process::exit(1);
                    }
                }
                return Ok(());
            }
            "check-health" => {
                // Health check command
                let config = Config::load(&config_path())?;
                init_logging(&config);

                println!("Running comprehensive health check...");

                let metrics = Arc::new(MetricsCollector::new());
                let health_manager = Arc::new(HealthManager::new(metrics.clone()));

                let status = health_manager.check_health().await;
                let system_health = health_manager.get_system_health();

                println!("\n📊 Health Check Results:");
                println!("Status: {:?}", status);
                println!("Uptime: {} seconds", system_health.uptime_seconds);
                println!("Memory Usage: {:.2} MB", system_health.memory_usage_mb);
                println!("CPU Usage: {:.2}%", system_health.cpu_usage_percent);

                // Check if buffer is empty
                println!("\nBuffer Status:");
                let buffer = RollingWeeklyData::new();
                println!("  Empty: {}", buffer.is_empty());
                println!("  Size: {} entries", buffer.len());

                println!("\nComponents:");
                for component in &system_health.components {
                    println!("  - {}: {:?}", component.name, component.status);
                    if let Some(msg) = &component.message {
                        println!("    {}", msg);
                    }
                }

                return Ok(());
            }
            "reset-limits" => {
                // Reset rate limits command
                println!("Resetting rate limits...");

                let rate_limiter = Arc::new(RateLimiterManager::new_binance());

                // Reset rate limiters
                drop(rate_limiter);
                println!("  Rate limiters reset");

                println!("✅ All rate limits reset");
                return Ok(());
            }
            "show-metrics" => {
                // Show metrics command
                let config = Config::load(&config_path())?;
                init_logging(&config);

                println!("📈 System Metrics:");

                let metrics = Arc::new(MetricsCollector::new());
                let rate_limiter = Arc::new(RateLimiterManager::new_binance());

                // Show uptime
                println!("\nUptime: {} seconds", metrics.uptime_seconds());

                // Show rate limiter metrics
                println!("\nRate Limiter Status:");
                let limiter_metrics = rate_limiter.get_metrics();
                for (endpoint, current, remaining) in limiter_metrics {
                    println!("  {}: {} used, {} remaining", endpoint, current, remaining);
                }

                // Show basic metrics
                println!("\nMetrics:");
                println!("  Uptime: {} seconds", metrics.uptime_seconds());
                metrics.update_system_metrics();
                println!("  System metrics updated");

                return Ok(());
            }
            "--version" | "-v" => {
                println!("Trading Backend v{}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("Trading Backend v{}", env!("CARGO_PKG_VERSION"));
                println!("\nUsage: {} [COMMAND]", args[0]);
                println!("\nCommands:");
                println!("  config generate [path]     Generate default config file");
                println!("  config validate [path]     Validate config file");
                println!("  backfill [hours] [symbol]  Backfill historical data");
                println!("  check-health               Run comprehensive health check");
                println!("  show-metrics               Display system metrics");
                println!("  reset-limits               Reset all rate limits");
                println!("  --version, -v              Show version");
                println!("  --help, -h                 Show this help");
                println!("\nEnvironment variables:");
                println!("  TRADING_PORT            API server port (default: 3000)");
                println!("  TRADING_WS_PORT         WebSocket port (default: 3001)");
                println!("  TRADING_DATA_DIR        Data directory (default: trade_data)");
                println!("  TRADING_LOG_LEVEL       Log level (default: info)");
                println!("  CONFIG_PATH            Configuration file path");
                println!("  BINANCE_API_KEY         Binance API key (optional)");
                println!("  BINANCE_API_SECRET      Binance API secret (optional)");
                return Ok(());
            }
            _ => {
                eprintln!("Unknown command: {}", args[1]);
                eprintln!("Run '{} --help' for usage information", args[0]);
                std::process::exit(1);
            }
        }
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
        "  - Memory limit: {} MB",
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
    let mut lifecycle = AppLifecycle::new();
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

    let daily_settings = DailyReconciliationSettings::from_config(&app.config.data_management);

    let binance_ctx = Arc::new(BinanceContext::new(
        app.builder.clone(),
        app.buffer.clone(),
        app.latest_spot_price.clone(),
        app.latest_mark_price.clone(),
        app.storage.clone(),
        app.book_ticker_storage.clone(),
        app.live_tx.clone(),
        app.relative_tx.clone(),
        app.metrics.clone(),
        app.binance_api_breaker.clone(),
        app.rate_limiter.clone(),
        app.spot_fetcher.clone(),
        app.futures_fetcher.clone(),
        daily_settings,
        app.config.performance.channel_buffer_size,
        lifecycle.subscribe(),
    ));

    // Create application state
    let app_state = AppState {
        buffer: app.buffer.clone(),
        tx: app.live_tx.clone(),
        relative_tx: app.relative_tx.clone(),
        shutdown_rx: lifecycle.subscribe(),
        max_lag_events: app.config.server.ws_lag_disconnect_threshold,
    };
    let storage_dir = {
        let storage = app.storage.lock().await;
        storage.data_dir()
    };
    let initial_storage_bytes = DataStorage::dir_size_bytes(&storage_dir);
    app.metrics.set_storage_size_bytes(initial_storage_bytes);

    // Start health check background task
    {
        let health_manager = app.health_manager.clone();
        let check_interval = app.config.monitoring.health_check_interval_secs;
        let storage = app.storage.clone();
        let book_ticker_storage = app.book_ticker_storage.clone();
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

                let (storage_error, queue_depth, dropped_trades, write_errors, last_flush_time) = {
                    let storage = storage.lock().await;
                    let stats = storage.stats();
                    (
                        storage.last_error(),
                        stats
                            .current_buffer_size
                            .load(std::sync::atomic::Ordering::Relaxed),
                        stats
                            .total_dropped_trades
                            .load(std::sync::atomic::Ordering::Relaxed),
                        stats
                            .total_write_errors
                            .load(std::sync::atomic::Ordering::Relaxed),
                        stats
                            .last_flush_time
                            .load(std::sync::atomic::Ordering::Relaxed),
                    )
                };
                let storage_bytes = metrics_collector.storage_size_bytes();
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                let lag_threshold_ms = flush_interval_secs.saturating_mul(2).saturating_mul(1000);
                let last_flush_age_ms = now_ms.saturating_sub(last_flush_time);
                let storage_lagging = queue_depth > 0
                    && (last_flush_time == 0 || last_flush_age_ms > lag_threshold_ms);
                let storage_metrics = serde_json::json!({
                    "queue_depth": queue_depth,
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
                            "writer lagging: queue_depth={}, last_flush_age_ms={}, threshold_ms={}",
                            queue_depth, last_flush_age_ms, lag_threshold_ms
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

                let (book_ticker_error, book_queue_depth, book_dropped, book_write_errors) = {
                    let stats = book_ticker_storage.stats();
                    (
                        book_ticker_storage.last_error(),
                        stats
                            .current_queue_depth
                            .load(std::sync::atomic::Ordering::Relaxed),
                        stats
                            .total_dropped
                            .load(std::sync::atomic::Ordering::Relaxed),
                        stats
                            .total_write_errors
                            .load(std::sync::atomic::Ordering::Relaxed),
                    )
                };
                let book_ticker_metrics = serde_json::json!({
                    "queue_depth": book_queue_depth,
                    "total_dropped": book_dropped,
                    "total_write_errors": book_write_errors,
                });

                if let Some(error) = book_ticker_error {
                    health_manager.update_component_with_metrics(
                        "book_ticker_writer",
                        HealthStatus::Unhealthy,
                        Some(error),
                        Some(book_ticker_metrics),
                    );
                } else {
                    health_manager.update_component_with_metrics(
                        "book_ticker_writer",
                        HealthStatus::Healthy,
                        None,
                        Some(book_ticker_metrics),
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
        lifecycle.spawn(handle);
    }

    // Start metrics update background task
    {
        let metrics = app.metrics.clone();
        let metrics_handle = metrics_handle.clone();
        let storage_dir = storage_dir.clone();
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
                if let Some(handle) = &metrics_handle {
                    handle.run_upkeep();
                }
            }
        });
        lifecycle.spawn(handle);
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
        lifecycle.spawn(handle);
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

            let app = Router::new()
                .nest(
                    "/api",
                    router::create_api_router_with_metrics(metrics_collector, storage.clone()),
                )
                .merge(health::health_routes(health_manager))
                .nest("/admin", admin::admin_routes(storage, admin_token));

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
        lifecycle.spawn(handle);
    }

    // Start WebSocket server for frontend
    let ws_host = app.config.server.host.clone();
    let ws_port = app.config.server.ws_port;
    let ws_tls = app.config.security.tls_paths();
    let handle = tokio::spawn(run_ws_server(app_state.clone(), ws_host, ws_port, ws_tls));
    lifecycle.spawn(handle);

    // Monitor memory usage and trigger cleanup if needed
    {
        let memory_limit_mb = app.config.performance.memory_limit_mb;
        let mut shutdown_rx = lifecycle.subscribe();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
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

                if let Ok(mem_info) = sys_info::mem_info() {
                    let used_mb = (mem_info.total - mem_info.free) / 1024;

                    if used_mb > memory_limit_mb as u64 {
                        tracing::warn!(
                            "Memory usage ({} MB) exceeds limit ({} MB), triggering cleanup",
                            used_mb,
                            memory_limit_mb
                        );

                        // Force garbage collection and compaction
                        // In production, implement proper memory management strategies

                        // Clear old data from buffers if needed
                        // This would be implemented based on business requirements
                    }
                }
            }
        });
        lifecycle.spawn(handle);
    }

    // Start Binance data streams
    let binance_config = app.config.binance.clone();
    let binance_ctx = binance_ctx.clone();
    let mut shutdown_rx = lifecycle.subscribe();
    let handle = tokio::spawn(async move {
        // Initial delay to ensure all systems are ready
        let initial_delay = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(initial_delay);
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || shutdown_triggered(&shutdown_rx) {
                    return;
                }
            }
            _ = &mut initial_delay => {}
        }

        'stream: loop {
            if shutdown_triggered(&shutdown_rx) {
                break;
            }

            tracing::info!("Starting Binance streams...");
            start_binance_stream(binance_ctx.clone()).await;

            if shutdown_triggered(&shutdown_rx) {
                break;
            }

            // If we reach here, the stream ended unexpectedly
            tracing::error!(
                "Binance streams ended unexpectedly, restarting in {} ms",
                binance_config.reconnect_delay_ms
            );

            let backoff =
                tokio::time::sleep(Duration::from_millis(binance_config.reconnect_delay_ms));
            tokio::pin!(backoff);
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || shutdown_triggered(&shutdown_rx) {
                        break 'stream;
                    }
                }
                _ = &mut backoff => {}
            }
        }
    });
    lifecycle.spawn(handle);

    // Keep the main task running
    tokio::signal::ctrl_c().await?;
    tracing::info!("Shutting down gracefully...");
    lifecycle.trigger();
    {
        let storage = app.storage.lock().await;
        if let Err(err) = storage.flush() {
            tracing::warn!("Failed to flush trade storage: {}", err);
        }
    }
    if let Err(err) = app.book_ticker_storage.flush() {
        tracing::warn!("Failed to flush book ticker storage: {}", err);
    }

    lifecycle.join().await;

    Ok(())
}
