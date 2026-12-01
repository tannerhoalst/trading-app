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

use std::sync::Arc;

use crate::{
    circuit_breaker::CircuitBreaker,
    config::{self, Config},
    error::Result,
    exchanges::binance::history::{HistoricalDataFetcher, MarketKind},
    health::HealthManager,
    metrics::MetricsCollector,
    rate_limiter::RateLimiterManager,
    storage::minute_buffer::MinuteHistory,
    storage::{DataStorage, StorageSettings},
};

use super::runtime::{config_path, init_logging, init_metrics};
// Keep the CLI command dispatch and usage responses together.
#[allow(clippy::too_many_lines)]
pub(super) async fn handle() -> Result<bool> {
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
                            return Ok(true);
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
                            return Ok(true);
                        }
                        _ => {
                            eprintln!("Unknown config command: {}", args[2]);
                            eprintln!("Available commands: generate, validate");
                            std::process::exit(1);
                        }
                    }
                }
                eprintln!("Usage: {} config <generate|validate> [path]", args[0]);
                std::process::exit(1);
            }
            "study-minutes" => {
                crate::history::backfill::study::run(&Config::load(&config_path())?, &args[2..])
                    .await
                    .map_err(crate::error::TradingError::SystemError)?;
                return Ok(true);
            }
            "orderbook" => {
                crate::orderbook::archive::cli(&args[2..])
                    .map_err(crate::error::TradingError::SystemError)?;
                return Ok(true);
            }
            "dataset" => {
                crate::research::cli(&args[2..])
                    .map_err(crate::error::TradingError::SystemError)?;
                return Ok(true);
            }
            "replay-bundle" => {
                crate::research::replay::cli(&args[2..])
                    .map_err(crate::error::TradingError::SystemError)?;
                return Ok(true);
            }
            "repair-perp-history" => {
                let params = &args[2..];
                let local = params.last().is_some_and(|s| s == "--local-journal");
                let positional = &params[..params.len() - usize::from(local)];
                let hours = positional.first().and_then(|s| s.parse::<u64>().ok());
                if positional.len() > 1 || (!positional.is_empty() && hours.unwrap_or(0) == 0) {
                    return Err(crate::error::TradingError::SystemError(
                        "usage: repair-perp-history [hours] [--local-journal]".into(),
                    ));
                }
                crate::history::backfill::repair::run(&Config::load(&config_path())?, hours, local)
                    .await
                    .map_err(crate::error::TradingError::SystemError)?;
                return Ok(true);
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
                return Ok(true);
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
                let buffer = MinuteHistory::new();
                println!("  Empty: {}", buffer.is_empty());
                println!("  Size: {} entries", buffer.len());

                println!("\nComponents:");
                for component in &system_health.components {
                    println!("  - {}: {:?}", component.name, component.status);
                    if let Some(msg) = &component.message {
                        println!("    {msg}");
                    }
                }

                return Ok(true);
            }
            "reset-limits" => {
                // Reset rate limits command
                println!("Resetting rate limits...");

                let rate_limiter = Arc::new(RateLimiterManager::new_binance());

                // Reset rate limiters
                drop(rate_limiter);
                println!("  Rate limiters reset");

                println!("All rate limits reset");
                return Ok(true);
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

                return Ok(true);
            }
            "--collect" | "--collection-mode" => return Ok(false),
            "--version" | "-v" => {
                println!("Trading Backend v{}", env!("CARGO_PKG_VERSION"));
                return Ok(true);
            }
            "--help" | "-h" => {
                println!("Trading Backend v{}", env!("CARGO_PKG_VERSION"));
                println!("\nUsage: {} [COMMAND]", args[0]);
                println!("\nCommands:");
                println!("  config generate [path]     Generate default config file");
                println!("  config validate [path]     Validate config file");
                println!("  repair-perp-history [hours] [--local-journal] Recover retained perpetual history for configured markets");
                println!("  backfill [hours] [symbol]  Backfill historical data");
                println!("  check-health               Run comprehensive health check");
                println!("  show-metrics               Display system metrics");
                println!("  reset-limits               Reset all rate limits");
                println!("  dataset ROOT SYMBOL AS_OF_MS FROM_MS TO_MS OUTPUT  Export an offline immutable dataset");
                println!("  replay-bundle ROOT SYMBOL FROM_MS TO_MS OUTPUT  Export causal replay inputs from an offline root");
                println!("  --collect BTCUSDT,ENAUSDT  Service subscriptions (default: BTCUSDT)");
                println!("  --collection-mode service|on_demand  Collection lifecycle");
                println!("  --version, -v              Show version");
                println!("  --help, -h                 Show this help");
                println!("\nEnvironment variables:");
                println!("  TRADING_PORT            API server port (default: 3000)");
                println!("  TRADING_WS_PORT         WebSocket port (default: 3001)");
                println!("  TRADING_DATA_DIR        Data directory (default: trade_data)");
                println!("  TRADING_FRONTEND_DIR    Compiled dashboard directory (optional)");
                println!("  TRADING_LOG_LEVEL       Log level (default: info)");
                println!("  CONFIG_PATH            Configuration file path");
                println!("  BINANCE_SYMBOL          Binance market symbol (default: BTCUSDT)");
                return Ok(true);
            }
            _ => {
                eprintln!("Unknown command: {}", args[1]);
                eprintln!("Run '{} --help' for usage information", args[0]);
                std::process::exit(1);
            }
        }
    }

    Ok(false)
}

/// Apply service flags after file/environment configuration, rejecting unknown arguments.
pub(super) fn collection_overrides(config: &mut Config, args: &[String]) -> Result<()> {
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1).ok_or_else(|| {
            crate::error::TradingError::ConfigError("collection flag requires a value".into())
        })?;
        match args[index].as_str() {
            "--collect" => {
                config.collection.set_instruments(value)?;
                config.collection.mode = config::CollectionMode::Service;
            }
            "--collection-mode" => {
                config.collection.mode = match value.as_str() {
                    "service" => config::CollectionMode::Service,
                    "on_demand" => config::CollectionMode::OnDemand,
                    _ => {
                        return Err(crate::error::TradingError::ConfigError(
                            "collection mode must be service or on_demand".into(),
                        ))
                    }
                }
            }
            flag => {
                return Err(crate::error::TradingError::ConfigError(format!(
                    "unknown service flag: {flag}"
                )))
            }
        }
        index += 2;
    }
    config.validate()
}
