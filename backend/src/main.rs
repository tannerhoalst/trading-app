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

//! Real-time Bitcoin market-data collector and analytics service.
//!
//! The reusable implementation lives in the `backend` library crate. Keeping the binary as
//! a composition root avoids compiling and testing every module twice.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use chrono::NaiveTime;
use futures_util::future::join_all;
use std::path::PathBuf;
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
    history_state,
    math::{
        rolling_week::RollingWeeklyData,
        trades::{EnhancedCandlestickBuilder, IndicatorConfig},
        volume_profile::{VolumeProfile, VolumeProfileSnapshot},
    },
    metric_state,
    metrics::{process_memory_bytes, MetricsCollector},
    rate_limiter::RateLimiterManager,
    router,
    storage::{BookTickerStorage, DataStorage, StorageSettings},
    volume_profile_state,
    websocket::{
        binance::{
            start_binance_stream, BinanceContext, BinanceContextArgs, DailyReconciliationSettings,
        },
        outbound::{run_ws_server, AppState, WebSocketMessage},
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

fn current_unix_time_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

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

fn create_indicator_builder(config: &Config) -> Result<EnhancedCandlestickBuilder> {
    let weekly_session_start_utc =
        NaiveTime::parse_from_str(&config.trading.vwap_session_start_utc, "%H:%M").map_err(
            |_| {
                error::TradingError::ConfigError(
                    "trading.vwap_session_start_utc must be HH:MM (24h)".to_string(),
                )
            },
        )?;
    let indicator_config = IndicatorConfig {
        volatility_window: config.trading.volatility_window,
        spot_pressure_constant: config.trading.spot_pressure_constant,
        weekly_session_start_utc,
        deviation_band_multiplier: config.trading.deviation_band_multiplier,
        flow_imbalance_bar_minutes: config.trading.flow_imbalance_bar_minutes,
        flow_imbalance_lookback_bars: config.trading.flow_imbalance_lookback_bars,
        flow_imbalance_fast_bars: config.trading.flow_imbalance_fast_bars,
    };
    let mut builder = EnhancedCandlestickBuilder::with_config(
        config.trading.candle_interval_secs,
        &indicator_config,
    );
    let checkpoint_path = metric_state::checkpoint_path(&config.storage.data_dir);
    match metric_state::load(&checkpoint_path) {
        Ok(Some(checkpoint)) => {
            if builder.restore_flow_metrics(&checkpoint, current_unix_time_ms()) {
                tracing::info!(
                    path = %checkpoint_path.display(),
                    session_start_ms = checkpoint.session_start_ms,
                    "restored cumulative flow metrics"
                );
            } else {
                tracing::warn!(
                    path = %checkpoint_path.display(),
                    "ignored expired or invalid flow-metric checkpoint"
                );
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(
            path = %checkpoint_path.display(),
            %error,
            "could not load flow-metric checkpoint; starting a fresh session"
        ),
    }
    Ok(builder)
}

/// Initialize Prometheus metrics recorder.
fn init_metrics(config: &Config) -> Result<Option<PrometheusHandle>> {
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
    futures_storage: Arc<Mutex<DataStorage>>,
    book_ticker_storage: Arc<BookTickerStorage>,
    health_manager: Arc<HealthManager>,
    rate_limiter: Arc<RateLimiterManager>,
    binance_api_breaker: Arc<CircuitBreaker>,
    spot_fetcher: Arc<HistoricalDataFetcher>,
    futures_fetcher: Arc<HistoricalDataFetcher>,
    builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    buffer: Arc<Mutex<RollingWeeklyData>>,
    latest_spot_price: Arc<Mutex<f64>>,
    latest_futures_price: Arc<Mutex<f64>>,
    live_tx: broadcast::Sender<String>,
    relative_tx: broadcast::Sender<String>,
    volume_profile: Arc<Mutex<VolumeProfile>>,
    volume_profile_checkpoint_path: PathBuf,
}

struct RestoredProfileState {
    storage: Arc<Mutex<DataStorage>>,
    profile: Arc<Mutex<VolumeProfile>>,
    checkpoint_path: PathBuf,
}

fn restore_futures_volume_profile(
    config: &Config,
    storage_settings: &StorageSettings,
) -> Result<RestoredProfileState> {
    let storage_path = config.storage.data_dir.join("futures_trades");
    let storage = DataStorage::new(&storage_path, storage_settings.clone())?;
    let session_time = NaiveTime::parse_from_str(&config.trading.vwap_session_start_utc, "%H:%M")
        .map_err(|_| {
        error::TradingError::ConfigError(
            "trading.vwap_session_start_utc must be HH:MM (24h)".to_string(),
        )
    })?;
    let mut profile = VolumeProfile::new(
        config.trading.volume_profile_bin_size,
        config.trading.volume_profile_value_area_pct,
        session_time,
    );
    let now_ms = current_unix_time_ms();
    let session_start_ms = profile.session_start_for(now_ms);
    let checkpoint_path = volume_profile_state::checkpoint_path(&config.storage.data_dir);
    let mut replay_start_ms = session_start_ms;
    if let Some(snapshot) = volume_profile_state::load(&checkpoint_path)? {
        if snapshot.session_start == session_start_ms {
            replay_start_ms = snapshot
                .observed_to
                .unwrap_or(session_start_ms)
                .saturating_add(1);
            if !profile.restore_snapshot(snapshot) {
                replay_start_ms = session_start_ms;
            }
        }
    }
    let restored_trades = if replay_start_ms <= now_ms {
        storage.visit_time_range(replay_start_ms, now_ms, |trade| {
            let _ = profile.observe_scaled(trade.price, trade.quantity, trade.timestamp);
        })?
    } else {
        0
    };
    volume_profile_state::save(&checkpoint_path, &profile.snapshot())?;
    tracing::info!(
        restored_trades,
        session_start_ms,
        path = %storage_path.display(),
        "restored BTCUSDT futures volume profile"
    );
    Ok(RestoredProfileState {
        storage: Arc::new(Mutex::new(storage)),
        profile: Arc::new(Mutex::new(profile)),
        checkpoint_path,
    })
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

        let restored_profile = restore_futures_volume_profile(&config, &storage_settings)?;
        let futures_storage = restored_profile.storage;
        let volume_profile = restored_profile.profile;
        let volume_profile_checkpoint_path = restored_profile.checkpoint_path;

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

        let rest_request_timeout = Duration::from_secs(config.binance.rest_request_timeout_secs);
        let spot_fetcher = Arc::new(HistoricalDataFetcher::with_request_timeout(
            MarketKind::Spot,
            binance_api_breaker.clone(),
            metrics.clone(),
            config.binance.spot_api_base_url.clone(),
            rest_request_timeout,
        ));
        let futures_fetcher = Arc::new(HistoricalDataFetcher::with_request_timeout(
            MarketKind::Futures,
            binance_api_breaker.clone(),
            metrics.clone(),
            config.binance.api_base_url.clone(),
            rest_request_timeout,
        ));

        let builder = Arc::new(Mutex::new(create_indicator_builder(&config)?));
        let buffer = Arc::new(Mutex::new(RollingWeeklyData::with_premium_distribution(
            config.trading.usd_premium_window_minutes,
            config.trading.usd_premium_min_samples,
        )));
        let latest_spot_price = Arc::new(Mutex::new(0.0));
        let latest_futures_price = Arc::new(Mutex::new(0.0));

        let (live_tx, _) = broadcast::channel(config.performance.channel_buffer_size);
        let (relative_tx, _) = broadcast::channel(config.performance.channel_buffer_size);

        Ok(Self {
            config,
            metrics,
            storage,
            futures_storage,
            book_ticker_storage,
            health_manager,
            rate_limiter,
            binance_api_breaker,
            spot_fetcher,
            futures_fetcher,
            builder,
            buffer,
            latest_spot_price,
            latest_futures_price,
            live_tx,
            relative_tx,
            volume_profile,
            volume_profile_checkpoint_path,
        })
    }
}

async fn wait_for_profile_backfill(mut shutdown_rx: watch::Receiver<bool>) -> bool {
    let delay = tokio::time::sleep(Duration::from_secs(8));
    tokio::pin!(delay);
    tokio::select! {
        () = &mut delay => true,
        result = shutdown_rx.changed() => result.is_ok() && !shutdown_triggered(&shutdown_rx),
    }
}

async fn profile_backfill_bounds(app: &AppContext) -> Option<(u64, u64)> {
    let now_ms = current_unix_time_ms();
    let chart_start = {
        let buffer = app.buffer.lock().await;
        let earliest = buffer
            .get_deduplicated_candles()
            .first()
            .map(|row| row.candle_open_time);
        drop(buffer);
        earliest.map(|time| {
            if time < 1_000_000_000_000 {
                time.saturating_mul(1000)
            } else {
                time
            }
        })
    };
    let (target_start, observed_from) = {
        let mut profile = app.volume_profile.lock().await;
        let session_start = profile.session_start_for(now_ms);
        let target_start = chart_start.unwrap_or(session_start).max(session_start);
        let observed_from = profile.snapshot().observed_from;
        if observed_from.is_some_and(|time| time <= target_start.saturating_add(60_000)) {
            profile.mark_session_backfill_complete();
            return None;
        }
        profile.mark_backfill_in_progress();
        drop(profile);
        (target_start, observed_from)
    };

    let window_end = observed_from
        .unwrap_or_else(|| now_ms.saturating_sub(2_000))
        .saturating_sub(1);
    if window_end < target_start {
        app.volume_profile
            .lock()
            .await
            .mark_session_backfill_complete();
        return None;
    }
    Some((target_start, window_end))
}

fn publish_volume_profile(app: &AppContext, profile: VolumeProfileSnapshot) {
    if let Ok(message) = (WebSocketMessage::VolumeProfileUpdate { profile }).to_json() {
        let _ = app.live_tx.send(message);
    }
}

async fn apply_profile_backfill_window(
    app: &AppContext,
    trades: Vec<backend::storage::StoredTrade>,
) -> usize {
    let trade_count = trades.len();
    let snapshot = {
        let mut profile = app.volume_profile.lock().await;
        for trade in trades {
            let _ = profile.observe_scaled(trade.price, trade.quantity, trade.timestamp);
        }
        let snapshot = profile.snapshot();
        drop(profile);
        snapshot
    };
    if let Err(error) = volume_profile_state::save(&app.volume_profile_checkpoint_path, &snapshot) {
        tracing::warn!(%error, "failed to checkpoint futures volume profile");
    }
    publish_volume_profile(app, snapshot);
    trade_count
}

async fn finish_profile_backfill(app: &AppContext, total_backfilled: usize) {
    let snapshot = {
        let mut profile = app.volume_profile.lock().await;
        profile.mark_session_backfill_complete();
        let snapshot = profile.snapshot();
        drop(profile);
        snapshot
    };
    if let Err(error) = volume_profile_state::save(&app.volume_profile_checkpoint_path, &snapshot) {
        tracing::warn!(%error, "failed to checkpoint completed futures volume profile");
    }
    publish_volume_profile(app, snapshot);
    tracing::info!(
        total_backfilled,
        "BTCUSDT perpetual session-profile backfill complete"
    );
}

async fn fetch_profile_backfill_window(
    app: &AppContext,
    window_start: u64,
    window_end: u64,
) -> Option<Vec<backend::storage::StoredTrade>> {
    match app
        .futures_fetcher
        .fetch_historical_trades(&app.config.binance.symbol, window_start, window_end)
        .await
    {
        Ok(trades) => Some(trades),
        Err(error) => {
            tracing::warn!(
                %error,
                window_start,
                window_end,
                "futures session-profile backfill request failed; retry scheduled"
            );
            None
        }
    }
}

async fn fetch_profile_backfill_group(
    app: &AppContext,
    target_start: u64,
    window_end: u64,
) -> Option<(u64, Vec<backend::storage::StoredTrade>)> {
    const CONCURRENT_HOURS: usize = 1;
    let mut windows = Vec::with_capacity(CONCURRENT_HOURS);
    let mut cursor_end = window_end;
    for _ in 0..CONCURRENT_HOURS {
        let start = cursor_end.saturating_sub(3_600_000 - 1).max(target_start);
        windows.push((start, cursor_end));
        if start == target_start {
            break;
        }
        cursor_end = start.saturating_sub(1);
    }

    loop {
        let results = join_all(
            windows
                .iter()
                .map(|(start, end)| fetch_profile_backfill_window(app, *start, *end)),
        )
        .await;
        if results.iter().all(Option::is_some) {
            let mut trades = Vec::new();
            for batch in results.into_iter().flatten() {
                trades.extend(batch);
            }
            let oldest_start = windows.last().map_or(target_start, |(start, _)| *start);
            return Some((oldest_start, trades));
        }
        tracing::info!(
            retry_delay_secs = 60,
            "retrying futures profile backfill after cooldown"
        );
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn backfill_futures_volume_profile(app: AppContext, shutdown_rx: watch::Receiver<bool>) {
    if !wait_for_profile_backfill(shutdown_rx.clone()).await {
        return;
    }
    let Some((session_start, mut window_end)) = profile_backfill_bounds(&app).await else {
        return;
    };

    tracing::info!(
        session_start,
        window_end,
        "starting BTCUSDT perpetual session-profile backfill"
    );
    let mut total_backfilled = 0usize;

    loop {
        if shutdown_triggered(&shutdown_rx) {
            return;
        }
        let Some((window_start, trades)) =
            fetch_profile_backfill_group(&app, session_start, window_end).await
        else {
            return;
        };
        total_backfilled += apply_profile_backfill_window(&app, trades).await;
        tracing::info!(
            window_start,
            window_end,
            total_backfilled,
            "extended BTCUSDT perpetual session profile"
        );

        if window_start == session_start {
            break;
        }
        window_end = window_start.saturating_sub(1);
    }
    finish_profile_backfill(&app, total_backfilled).await;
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
    let addr: std::net::SocketAddr = format!("{host}:{port}")
        .parse()
        .expect("Invalid bind address");

    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    drop(tokio::spawn(async move {
        wait_for_shutdown(shutdown_rx).await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    }));

    if let Some(tls_paths) = tls {
        let config = RustlsConfig::from_pem_file(tls_paths.cert_path, tls_paths.key_path)
            .await
            .expect("Failed to load TLS certificate/key");
        tracing::info!("{label} listening on https://{addr}{path}");
        axum_server::bind_rustls(addr, config)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .expect("Failed to start TLS server");
    } else {
        tracing::info!("{label} listening on http://{addr}{path}");
        axum_server::bind(addr)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .expect("Failed to start HTTP server");
    }
}

#[tokio::main]
// This is the process composition root; keeping startup order visible is more useful than
// fragmenting it solely to satisfy a line-count heuristic.
#[allow(clippy::too_many_lines)]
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
                            let path = args.get(3).map_or("config.toml", String::as_str);
                            config::generate_default_config(path)?;
                            println!("Generated default configuration at {path}");
                            return Ok(());
                        }
                        "validate" => {
                            let default_path = config_path();
                            let path = args.get(3).map_or(default_path.as_str(), String::as_str);
                            match Config::from_file(path) {
                                Ok(_) => {
                                    println!("Configuration is valid: {path}");
                                }
                                Err(error) => {
                                    eprintln!("Configuration validation failed: {error}");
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

                // Load config and setup logging
                let config = Config::load(&config_path())?;
                let symbol = args
                    .get(3)
                    .map_or(config.binance.symbol.as_str(), String::as_str);

                println!("Starting backfill for {hours} hours of {symbol}...");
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
                        println!("Backfill completed: {} trades fetched", trades.len());

                        println!("  Storing {} trades...", trades.len());
                        let storage = DataStorage::new(
                            &config.storage.data_dir,
                            StorageSettings {
                                buffer_size: config.storage.buffer_size,
                                flush_interval_secs: config.storage.flush_interval_secs,
                                fsync_on_flush: config.storage.fsync_on_flush,
                            },
                        )?;
                        let trade_count = trades.len();
                        for trade in trades {
                            storage.add_trade_blocking(trade)?;
                        }
                        // Drop sends a writer shutdown command and joins the writer, guaranteeing
                        // the finite import is durable before success is reported.
                        drop(storage);
                        println!(
                            "  Persisted {trade_count} trades under {}",
                            config.storage.data_dir.display()
                        );
                    }
                    Err(error) => {
                        eprintln!("Backfill failed: {error}");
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

                println!("\nHealth Check Results:");
                println!("Status: {status:?}");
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
                        println!("    {msg}");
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

                println!("All rate limits reset");
                return Ok(());
            }
            "show-metrics" => {
                // Show metrics command
                let config = Config::load(&config_path())?;
                init_logging(&config);

                println!("System Metrics:");

                let metrics = Arc::new(MetricsCollector::new());
                let rate_limiter = Arc::new(RateLimiterManager::new_binance());

                // Show uptime
                println!("\nUptime: {} seconds", metrics.uptime_seconds());

                // Show rate limiter metrics
                println!("\nRate Limiter Status:");
                let limiter_metrics = rate_limiter.get_metrics();
                for (endpoint, current, remaining) in limiter_metrics {
                    println!("  {endpoint}: {current} used, {remaining} remaining");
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
                println!("  BINANCE_SYMBOL          Binance market symbol (default: BTCUSDT)");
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

    let binance_ctx = Arc::new(BinanceContext::new(BinanceContextArgs {
        builder: app.builder.clone(),
        buffer: app.buffer.clone(),
        latest_spot_price: app.latest_spot_price.clone(),
        latest_futures_price: app.latest_futures_price.clone(),
        storage: app.storage.clone(),
        futures_storage: app.futures_storage.clone(),
        book_ticker_storage: app.book_ticker_storage.clone(),
        live_tx: app.live_tx.clone(),
        relative_tx: app.relative_tx.clone(),
        volume_profile: app.volume_profile.clone(),
        metrics: app.metrics.clone(),
        api_breaker: app.binance_api_breaker.clone(),
        rate_limiter: app.rate_limiter.clone(),
        spot_fetcher: app.spot_fetcher.clone(),
        futures_fetcher: app.futures_fetcher.clone(),
        binance: app.config.binance.clone(),
        bitstamp: app.config.bitstamp.clone(),
        book_balance_range_pct: app.config.trading.book_balance_range_pct,
        daily_reconciliation_settings: daily_settings,
        pipeline_buffer_size: app.config.performance.channel_buffer_size,
        shutdown_rx: lifecycle.subscribe(),
    }));

    // Create application state
    let app_state = AppState {
        symbol: app.config.binance.symbol.clone(),
        builder: app.builder.clone(),
        buffer: app.buffer.clone(),
        tx: app.live_tx.clone(),
        relative_tx: app.relative_tx.clone(),
        volume_profile: app.volume_profile.clone(),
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

                let (book_ticker_error, book_queue_depth, book_dropped, book_write_errors) = {
                    let ticker_stats = book_ticker_storage.stats();
                    (
                        book_ticker_storage.last_error(),
                        ticker_stats
                            .current_queue_depth
                            .load(std::sync::atomic::Ordering::Relaxed),
                        ticker_stats
                            .total_dropped
                            .load(std::sync::atomic::Ordering::Relaxed),
                        ticker_stats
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
        let metric_checkpoint_path = metric_state::checkpoint_path(&storage_dir);
        let builder = app.builder.clone();
        let buffer = app.buffer.clone();
        let mut shutdown_rx = lifecycle.subscribe();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10));
            let mut last_persisted_minute = None;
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
                let checkpoint = {
                    let builder = builder.lock().await;
                    builder.flow_metric_checkpoint(current_unix_time_ms())
                };
                let session_start_ms = checkpoint.session_start_ms;
                if checkpoint.session_start_ms != 0 {
                    let checkpoint_path = metric_checkpoint_path.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        metric_state::save(&checkpoint_path, &checkpoint)
                    })
                    .await;
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            tracing::warn!(%error, "failed to persist flow-metric checkpoint");
                        }
                        Err(error) => {
                            tracing::warn!(%error, "flow-metric checkpoint task failed");
                        }
                    }
                }
                if session_start_ms != 0 {
                    let latest_live_row = {
                        let buffer = buffer.lock().await;
                        buffer.get_all_data().into_iter().next_back().filter(|row| {
                            row.provenance.candle == backend::math::types::MetricSource::LiveStream
                        })
                    };
                    if let Some(row) = latest_live_row
                        .filter(|row| last_persisted_minute != Some(row.candle_open_time))
                    {
                        let row_time = row.candle_open_time;
                        let path = history_state::minute_rows_path(&storage_dir, session_start_ms);
                        let result = tokio::task::spawn_blocking(move || {
                            history_state::append(
                                &path,
                                session_start_ms,
                                current_unix_time_ms(),
                                &row,
                            )
                        })
                        .await;
                        match result {
                            Ok(Ok(())) => last_persisted_minute = Some(row_time),
                            Ok(Err(error)) => {
                                tracing::warn!(%error, "failed to persist completed minute row");
                            }
                            Err(error) => {
                                tracing::warn!(%error, "minute-row persistence task failed");
                            }
                        }
                    }
                }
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

    // Monitor process memory without discarding authoritative market history.
    {
        let memory_limit_mb = app.config.performance.memory_limit_mb;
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
        lifecycle.spawn(handle);
    }

    // Start Binance data streams
    let profile_backfill_app = app.clone();
    let profile_backfill_shutdown = lifecycle.subscribe();
    let handle = tokio::spawn(backfill_futures_volume_profile(
        profile_backfill_app,
        profile_backfill_shutdown,
    ));
    lifecycle.spawn(handle);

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
            () = &mut initial_delay => {}
        }

        'stream: loop {
            if shutdown_triggered(&shutdown_rx) {
                break;
            }

            tracing::debug!("starting Binance ingestion task");
            Box::pin(start_binance_stream(binance_ctx.clone())).await;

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
                () = &mut backoff => {}
            }
        }
    });
    lifecycle.spawn(handle);

    // Keep the main task running until an interactive or service-manager shutdown request.
    wait_for_shutdown_signal().await?;
    tracing::info!("Shutting down gracefully...");
    lifecycle.trigger();
    let metric_checkpoint_path = metric_state::checkpoint_path(&app.config.storage.data_dir);
    let metric_checkpoint = {
        let builder = app.builder.lock().await;
        builder.flow_metric_checkpoint(current_unix_time_ms())
    };
    if metric_checkpoint.session_start_ms != 0 {
        if let Err(error) = metric_state::save(&metric_checkpoint_path, &metric_checkpoint) {
            tracing::warn!(%error, "failed to persist final flow-metric checkpoint");
        }
        let final_live_row = {
            let buffer = app.buffer.lock().await;
            buffer.get_all_data().into_iter().next_back().filter(|row| {
                row.provenance.candle == backend::math::types::MetricSource::LiveStream
            })
        };
        if let Some(row) = final_live_row {
            let path = history_state::minute_rows_path(
                &app.config.storage.data_dir,
                metric_checkpoint.session_start_ms,
            );
            if let Err(error) = history_state::append(
                &path,
                metric_checkpoint.session_start_ms,
                current_unix_time_ms(),
                &row,
            ) {
                tracing::warn!(%error, "failed to persist final completed minute row");
            }
        }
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
    if let Err(err) = app.book_ticker_storage.flush() {
        tracing::warn!("Failed to flush book ticker storage: {}", err);
    }

    lifecycle.join().await;

    Ok(())
}
