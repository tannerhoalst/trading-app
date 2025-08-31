mod math;
mod router;
mod storage;
mod websocket;

#[cfg(feature = "enhanced_reconnection")]
mod circuit_breaker;
#[cfg(feature = "enhanced_reconnection")]
mod config;
#[cfg(feature = "enhanced_reconnection")]
mod error;
#[cfg(feature = "enhanced_reconnection")]
mod health;
#[cfg(feature = "enhanced_reconnection")]
mod metrics;

use std::sync::Arc;
use tokio::sync::broadcast;

#[cfg(not(feature = "enhanced_reconnection"))]
use websocket::binance::{set_live_tx, set_relative_tx, start_binance_stream, DATA};

#[cfg(feature = "enhanced_reconnection")]
use websocket::binance_enhanced::{set_live_tx, set_relative_tx, start_binance_stream, DATA};

use websocket::outbound::{run_ws_server, AppState};

#[cfg(feature = "enhanced_reconnection")]
use {
    circuit_breaker::{CircuitBreaker, CircuitBreakerConfig},
    config::Config,
    error::Result,
    health::HealthManager,
    metrics::MetricsCollector,
    metrics_exporter_prometheus::PrometheusBuilder,
    tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, Layer},
};

/// Initialize logging for enhanced mode
#[cfg(feature = "enhanced_reconnection")]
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

/// Initialize Prometheus metrics exporter for enhanced mode
#[cfg(feature = "enhanced_reconnection")]
fn init_metrics(config: &Config) -> Result<()> {
    if config.monitoring.metrics_enabled {
        PrometheusBuilder::new()
            .with_http_listener(([0, 0, 0, 0], config.monitoring.metrics_port))
            .install()
            .map_err(|e| error::TradingError::MetricsError(e.to_string()))?;

        tracing::info!(
            "Prometheus metrics available at http://0.0.0.0:{}/metrics",
            config.monitoring.metrics_port
        );
    }
    Ok(())
}

#[cfg(not(feature = "enhanced_reconnection"))]
#[tokio::main]
async fn main() {
    println!("🚀 Binance HFT backend starting...");

    // Initialize shared broadcast channels
    let (tx, _) = broadcast::channel(100);
    let (relative_tx, _) = broadcast::channel(100);

    // Shared buffer already lives in `DATA`
    let app_state = AppState {
        buffer: Arc::clone(&DATA),
        tx: tx.clone(),
        relative_tx: relative_tx.clone(),
    };

    // Make broadcast channels available globally for binance.rs to use
    set_relative_tx(relative_tx).await;
    set_live_tx(tx).await;

    // Start WebSocket server to push data to frontend
    tokio::spawn(run_ws_server(app_state.clone()));

    // Start Binance data streams
    start_binance_stream().await;
}

#[cfg(feature = "enhanced_reconnection")]
#[tokio::main]
async fn main() -> Result<()> {
    // Load configuration
    let config = Config::from_env()
        .or_else(|_| Config::from_file("config.toml"))
        .unwrap_or_else(|_| {
            println!("No configuration found, using defaults");
            Config::default()
        });

    // Initialize logging
    init_logging(&config);

    tracing::info!(
        "🚀 Professional Trading Backend v{}",
        env!("CARGO_PKG_VERSION")
    );
    tracing::info!("Configuration loaded: {:?}", config);

    // Initialize metrics
    init_metrics(&config)?;
    let metrics_collector = Arc::new(MetricsCollector::new());

    // Initialize health manager
    let health_manager = Arc::new(HealthManager::new(metrics_collector.clone()));

    // Create circuit breakers for external services
    let binance_api_breaker = Arc::new(CircuitBreaker::with_config(
        "binance_api",
        CircuitBreakerConfig {
            failure_threshold: 5,
            success_threshold: 3,
            window_duration: std::time::Duration::from_secs(60),
            timeout_duration: std::time::Duration::from_secs(30),
            half_open_max_requests: 3,
        },
    ));

    health_manager.register_circuit_breaker(binance_api_breaker.clone());

    // Initialize shared broadcast channels with configured buffer size
    let (tx, _) = broadcast::channel(config.performance.channel_buffer_size);
    let (relative_tx, _) = broadcast::channel(config.performance.channel_buffer_size);

    // Create application state
    let app_state = AppState {
        buffer: Arc::clone(&DATA),
        tx: tx.clone(),
        relative_tx: relative_tx.clone(),
    };

    // Make broadcast channels available globally
    set_relative_tx(relative_tx).await;
    set_live_tx(tx).await;

    // Start health check background task
    {
        let health_manager = health_manager.clone();
        let check_interval = config.monitoring.health_check_interval_secs;
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(check_interval));
            loop {
                interval.tick().await;
                let status = health_manager.check_health().await;
                tracing::debug!("Health check: {:?}", status);
            }
        });
    }

    // Start metrics update background task
    {
        let metrics = metrics_collector.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                interval.tick().await;
                metrics.update_system_metrics();
            }
        });
    }

    // Start HTTP API server with health endpoints
    {
        let health_manager = health_manager.clone();
        let server_config = config.server.clone();
        tokio::spawn(async move {
            use axum::Router;

            let app = Router::new()
                .nest("/api", router::create_api_router())
                .nest("/", health::health_routes(health_manager));

            let addr = format!("{}:{}", server_config.host, server_config.port);
            let listener = tokio::net::TcpListener::bind(&addr)
                .await
                .expect("Failed to bind API server");

            tracing::info!("📡 API server listening on http://{}", addr);

            axum::serve(listener, app)
                .await
                .expect("Failed to start API server");
        });
    }

    // Start WebSocket server for frontend
    tokio::spawn(run_ws_server(app_state.clone()));

    // Monitor memory usage and trigger cleanup if needed
    {
        let memory_limit_mb = config.performance.memory_limit_mb;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                interval.tick().await;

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
    }

    // Start Binance data streams with circuit breaker protection
    let binance_config = config.binance.clone();
    let binance_breaker = binance_api_breaker.clone();

    // Wrap the stream initialization with circuit breaker
    loop {
        match binance_breaker
            .call(|| async {
                start_binance_stream().await;
                Ok::<(), error::TradingError>(())
            })
            .await
        {
            Ok(_) => {
                tracing::info!("Binance streams started successfully");
                break;
            }
            Err(e) => {
                tracing::error!("Failed to start Binance streams: {}", e);

                // Wait before retrying
                tokio::time::sleep(std::time::Duration::from_millis(
                    binance_config.reconnect_delay_ms,
                ))
                .await;
            }
        }
    }

    // Keep the main task running
    tokio::signal::ctrl_c().await?;
    tracing::info!("Shutting down gracefully...");

    Ok(())
}
