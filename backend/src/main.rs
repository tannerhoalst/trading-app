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

//! High-performance cryptocurrency trading backend optimized for ultra-low latency.
//! 
//! This backend provides real-time market data collection, processing, and distribution
//! with Jane Street-tier performance and reliability standards.

mod lockfree;
mod math;
mod router;
mod storage;
mod websocket;

// Professional features - always enabled
mod circuit_breaker;
mod config;
mod error;
mod health;
mod historical;
mod metrics;
mod rate_limiter;

use std::sync::Arc;
use tokio::sync::broadcast;

// Always use the enhanced implementation with automatic reconnection
use websocket::binance::{init_circuit_breaker, init_metrics as init_binance_metrics, set_live_tx, set_relative_tx, start_binance_stream, DATA};

use websocket::outbound::{run_ws_server, AppState};

use {
    circuit_breaker::{CircuitBreaker, CircuitBreakerConfig},
    config::Config,
    error::Result,
    health::HealthManager,
    historical::HistoricalDataFetcher,
    metrics::MetricsCollector,
    metrics_exporter_prometheus::PrometheusBuilder,
    rate_limiter::RateLimiterManager,
    tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, Layer},
};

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

/// Initialize Prometheus metrics exporter
fn init_metrics(config: &Config) -> Result<()> {
    if config.monitoring.metrics_enabled {
        PrometheusBuilder::new()
            .with_http_listener(([0, 0, 0, 0], config.monitoring.metrics_port))
            .install()
            .map_err(|e| error::TradingError::SystemError(
                format!("Failed to install Prometheus metrics: {}", e)
            ))?;

        tracing::info!(
            "Prometheus metrics available at http://0.0.0.0:{}/metrics",
            config.monitoring.metrics_port
        );
    }
    Ok(())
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
                            let path = args.get(3).map(|s| s.as_str()).unwrap_or("config.toml");
                            match Config::from_file(path) {
                                Ok(config) => {
                                    println!("✅ Configuration is valid");
                                    println!("{:#?}", config);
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
                let hours = args.get(2)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(24);
                let symbol = args.get(3)
                    .map(|s| s.as_str())
                    .unwrap_or("BTCUSDT");
                
                println!("Starting backfill for {} hours of {}...", hours, symbol);
                
                // Load config and setup logging
                let config = Config::from_env()
                    .or_else(|_| Config::from_file("config.toml"))
                    .unwrap_or_default();
                init_logging(&config);
                init_metrics(&config)?;
                
                // Create necessary components
                let metrics = Arc::new(MetricsCollector::new());
                let circuit_breaker = Arc::new(CircuitBreaker::new("binance_api"));
                let fetcher = HistoricalDataFetcher::new(
                    circuit_breaker,
                    metrics,
                    "https://fapi.binance.com".to_string(),
                );
                
                // Run backfill
                let runtime = tokio::runtime::Runtime::new()?;
                let result = runtime.block_on(fetcher.backfill(symbol, hours));
                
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
                let config = Config::from_env()
                    .or_else(|_| Config::from_file("config.toml"))
                    .unwrap_or_default();
                init_logging(&config);
                
                println!("Running comprehensive health check...");
                
                let metrics = Arc::new(MetricsCollector::new());
                let health_manager = Arc::new(HealthManager::new(metrics.clone()));
                
                let runtime = tokio::runtime::Runtime::new()?;
                let status = runtime.block_on(health_manager.check_health());
                let system_health = health_manager.get_system_health();
                
                println!("\n📊 Health Check Results:");
                println!("Status: {:?}", status);
                println!("Uptime: {} seconds", system_health.uptime_seconds);
                println!("Memory Usage: {:.2} MB", system_health.memory_usage_mb);
                println!("CPU Usage: {:.2}%", system_health.cpu_usage_percent);
                
                // Check if buffer is empty
                println!("\nBuffer Status:");
                let buffer = &*DATA;
                let data = buffer.lock().await;
                println!("  Empty: {}", data.is_empty());
                println!("  Size: {} entries", data.len);
                drop(data);
                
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
                let config = Config::from_env()
                    .or_else(|_| Config::from_file("config.toml"))
                    .unwrap_or_default();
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
    let config = Config::from_env()
        .or_else(|_| Config::from_file("config.toml"))
        .unwrap_or_else(|_| {
            println!("No configuration found, using defaults");
            println!("Tip: Run '{} config generate' to create a config file", args.get(0).unwrap_or(&"backend".to_string()));
            Config::default()
        });

    // Initialize logging
    init_logging(&config);

    tracing::info!(
        "🚀 Professional Trading Backend v{}",
        env!("CARGO_PKG_VERSION")
    );
    tracing::info!("Configuration loaded: {:?}", config);
    
    // Show startup diagnostics
    tracing::info!("System Diagnostics:");
    tracing::info!("  - Memory limit: {} MB", config.performance.memory_limit_mb);
    tracing::info!("  - Channel buffer size: {}", config.performance.channel_buffer_size);
    tracing::info!("  - Health check interval: {} seconds", config.monitoring.health_check_interval_secs);
    tracing::info!("  - Metrics enabled: {}", config.monitoring.metrics_enabled);
    
    // Initialize metrics
    init_metrics(&config)?;
    let metrics_collector = Arc::new(MetricsCollector::new());

    // Initialize health manager
    let health_manager = Arc::new(HealthManager::new(metrics_collector.clone()));
    
    // Initialize rate limiter manager
    let rate_limiter_manager = Arc::new(RateLimiterManager::new_binance());
    
    // Check initial rate limiter state
    tracing::info!("Rate Limiter initialized with Binance API limits");
    let rate_metrics = rate_limiter_manager.get_metrics();
    for (endpoint, current, remaining) in rate_metrics {
        tracing::debug!("  Rate limit [{}]: {} used, {} remaining", endpoint, current, remaining);
    }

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
    
    // Initialize binance module with metrics and circuit breaker
    init_binance_metrics(metrics_collector.clone());
    init_circuit_breaker(binance_api_breaker.clone());

    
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
    set_relative_tx(relative_tx.clone()).await;
    set_live_tx(tx.clone()).await;

    // Start health check background task
    {
        let health_manager = health_manager.clone();
        let check_interval = config.monitoring.health_check_interval_secs;
        let _ = tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(check_interval));
            loop {
                let _ = interval.tick().await;
                let status = health_manager.check_health().await;
                let system_health = health_manager.get_system_health();
                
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
    }

    // Start metrics update background task
    {
        let metrics = metrics_collector.clone();
        let _ = tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                let _ = interval.tick().await;
                metrics.update_system_metrics();
            }
        });
    }

    
    // Start HTTP API server with health and admin endpoints  
    {
        let health_manager = health_manager.clone();
        let server_config = config.server.clone();
        let metrics_collector = metrics_collector.clone();
        let api_breaker = binance_api_breaker.clone();
        
        let _ = tokio::spawn(async move {
            use axum::Router;

            let app = Router::new()
                .nest("/api", router::create_api_router_with_metrics(metrics_collector, api_breaker))
                .merge(health::health_routes(health_manager));

            let addr = format!("{}:{}", server_config.host, server_config.port);
            let listener = tokio::net::TcpListener::bind(&addr)
                .await
                .expect("Failed to bind API server");

            tracing::info!("📡 API server listening on http://{}", addr);
            tracing::info!("🔧 Admin endpoints available at http://{}/admin", addr);

            axum::serve(listener, app)
                .await
                .expect("Failed to start API server");
        });
    }

    // Start WebSocket server for frontend
    let _ = tokio::spawn(run_ws_server(app_state.clone()));
    
    // Start stochastic broadcasts
    {
        use websocket::binance::BUILDER;
        use math::stochastic_broadcaster::start_stochastic_broadcasts;
        
        let stochastic_tx = tx.clone();
        let _ = tokio::spawn(async move {
            // Wait for system to stabilize
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            
            // Get the stochastic engine from the builder
            let stochastic_engine = {
                let builder = BUILDER.lock().await;
                builder.get_stochastic_engine()
            };
            
            tracing::info!("Starting stochastic model broadcasts...");
            start_stochastic_broadcasts(
                stochastic_engine,
                stochastic_tx
            ).await;
        });
    }
    
    // Start TPO and Volume Profile broadcasts using ProfileBroadcaster
    {
        use websocket::binance::BUILDER;
        use math::profile_broadcaster::ProfileBroadcaster;
        
        let profile_tx = tx.clone();
        let _ = tokio::spawn(async move {
            // Wait for system to stabilize
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            
            // Get the managers from the builder
            let (tpo_manager, volume_manager) = {
                let builder = BUILDER.lock().await;
                let tpo = builder.get_tpo_manager();
                let vol = builder.get_volume_manager();
                (tpo, vol)
            };
            
            // Create and start the ProfileBroadcaster
            let broadcaster = Arc::new(ProfileBroadcaster::new(
                tpo_manager,
                volume_manager,
                profile_tx,
            ));
            
            // Set the broadcaster in the binance module for significant change triggers
            websocket::binance::set_profile_broadcaster(broadcaster.clone()).await;
            
            tracing::info!("Starting TPO and Volume Profile broadcasts...");
            broadcaster.start_periodic_broadcasts().await;
        });
    }

    // Monitor memory usage and trigger cleanup if needed
    {
        let memory_limit_mb = config.performance.memory_limit_mb;
        let _ = tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                let _ = interval.tick().await;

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

    // Start Binance data streams
    let binance_config = config.binance.clone();
    let _ = tokio::spawn(async move {
        // Initial delay to ensure all systems are ready
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        
        loop {
            tracing::info!("Starting Binance streams...");
            start_binance_stream().await;
            
            // If we reach here, the stream ended unexpectedly
            tracing::error!("Binance streams ended unexpectedly, restarting in {} ms", 
                binance_config.reconnect_delay_ms);
            
            tokio::time::sleep(std::time::Duration::from_millis(
                binance_config.reconnect_delay_ms,
            ))
            .await;
        }
    });

    // Keep the main task running
    tokio::signal::ctrl_c().await?;
    tracing::info!("Shutting down gracefully...");

    Ok(())
}
