use crate::error::{Result, TradingError};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::path::Path;

/// Main configuration for the trading backend
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub server: ServerConfig,
    pub binance: BinanceConfig,
    pub storage: StorageConfig,
    pub performance: PerformanceConfig,
    pub monitoring: MonitoringConfig,
    pub security: SecurityConfig,
    pub trading: TradingConfig,
    pub data_management: DataManagementConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub ws_port: u16,
    pub max_connections: usize,
    pub connection_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub ws_lag_disconnect_threshold: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinanceConfig {
    pub spot_ws_url: String,
    pub futures_ws_url: String,
    pub spot_api_base_url: String,
    pub api_base_url: String,
    pub reconnect_delay_ms: u64,
    pub max_reconnect_delay_ms: u64,
    pub heartbeat_interval_secs: u64,
    pub api_key: Option<String>,
    pub api_secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    pub data_dir: PathBuf,
    pub compression_enabled: bool,
    pub compression_level: u32,
    pub buffer_size: usize,
    pub flush_interval_secs: u64,
    pub fsync_on_flush: bool,
    pub use_binary_format: bool,
    pub archive_after_days: u32,
    pub cleanup_after_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceConfig {
    pub channel_buffer_size: usize,
    pub max_buffer_size: usize,
    pub worker_threads: usize,
    pub async_runtime_threads: usize,
    pub enable_profiling: bool,
    pub memory_limit_mb: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitoringConfig {
    pub metrics_enabled: bool,
    pub metrics_port: u16,
    pub health_check_interval_secs: u64,
    pub log_level: String,
    pub log_format: LogFormat,
    pub enable_jaeger: bool,
    pub jaeger_endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecurityConfig {
    pub admin_token: Option<String>,
    pub metrics_token: Option<String>,
    pub allow_insecure_http: bool,
    pub tls_cert_path: Option<PathBuf>,
    pub tls_key_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct TlsPaths {
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

impl SecurityConfig {
    pub fn tls_paths(&self) -> Option<TlsPaths> {
        match (&self.tls_cert_path, &self.tls_key_path) {
            (Some(cert_path), Some(key_path)) => Some(TlsPaths {
                cert_path: cert_path.clone(),
                key_path: key_path.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradingConfig {
    pub candle_interval_secs: u64,
    pub volatility_window: usize,
    pub vwap_session_start_utc: String,
    pub deviation_band_multiplier: f64,
    pub book_balance_range_pct: f64,
    pub spot_pressure_constant: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataManagementConfig {
    pub enable_daily_reconciliation: bool,
    /// Expected publish time for Binance daily aggregated trades (HH:MM in UTC)
    pub daily_publish_time_utc: String,
    /// Additional delay in minutes before triggering reconciliation
    pub publish_grace_minutes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Json,
    Pretty,
    Compact,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 3000,
                ws_port: 3001,
                max_connections: 100,
                connection_timeout_secs: 30,
                request_timeout_secs: 10,
                ws_lag_disconnect_threshold: 5,
            },
            binance: BinanceConfig {
                spot_ws_url: "wss://stream.binance.com:9443/ws/btcusdt@trade".to_string(),
                futures_ws_url: "wss://fstream.binance.com/stream?streams=btcusdt@trade"
                    .to_string(),
                spot_api_base_url: "https://api.binance.com".to_string(),
                api_base_url: "https://fapi.binance.com".to_string(),
                reconnect_delay_ms: 500,
                max_reconnect_delay_ms: 30000,
                heartbeat_interval_secs: 60,
                api_key: None,
                api_secret: None,
            },
            storage: StorageConfig {
                data_dir: PathBuf::from("trade_data"),
                compression_enabled: true,
                compression_level: 6,
                buffer_size: 1000,
                flush_interval_secs: 30,
                fsync_on_flush: false,
                use_binary_format: true,
                archive_after_days: 7,
                cleanup_after_days: 30,
            },
            performance: PerformanceConfig {
                channel_buffer_size: 1000,
                max_buffer_size: 10080, // 7 days of 1-min candles
                worker_threads: 2,
                async_runtime_threads: 4,
                enable_profiling: false,
                memory_limit_mb: 200, // Raspberry Pi constraint
            },
            monitoring: MonitoringConfig {
                metrics_enabled: true,
                metrics_port: 9090,
                health_check_interval_secs: 60,
                log_level: "info".to_string(),
                log_format: LogFormat::Compact,
                enable_jaeger: false,
                jaeger_endpoint: None,
            },
            security: SecurityConfig {
                admin_token: None,
                metrics_token: None,
                allow_insecure_http: false,
                tls_cert_path: None,
                tls_key_path: None,
            },
            trading: TradingConfig {
                candle_interval_secs: 60,
                volatility_window: 100,
                vwap_session_start_utc: "13:30".to_string(), // NY opening
                deviation_band_multiplier: 2.5,
                book_balance_range_pct: 5.0,
                spot_pressure_constant: 1.0,
            },
            data_management: DataManagementConfig {
                enable_daily_reconciliation: true,
                daily_publish_time_utc: "10:00".to_string(),
                publish_grace_minutes: 5,
            },
        }
    }
}

impl Config {
    /// Load configuration from file
    pub fn from_file(path: &str) -> Result<Self> {
        let contents = std::fs::read_to_string(path).map_err(|e| TradingError::StorageError(e))?;

        let config: Config = toml::from_str(&contents)
            .map_err(|e| TradingError::ConfigError(format!("Failed to parse config: {}", e)))?;

        config.validate()?;
        Ok(config)
    }

    /// Load configuration from file when present, applying env overrides when set.
    pub fn load(path: &str) -> Result<Self> {
        let file_path = Path::new(path);
        let mut config = if file_path.exists() {
            Self::from_file(path)?
        } else {
            return Err(TradingError::ConfigError(format!(
                "Missing configuration file: {}",
                file_path.display()
            )));
        };

        config.apply_env_overrides()?;
        config.validate()?;
        Ok(config)
    }

    /// Apply environment overrides in-place.
    pub fn apply_env_overrides(&mut self) -> Result<()> {
        if let Ok(port) = std::env::var("TRADING_PORT") {
            self.server.port = port
                .parse()
                .map_err(|_| TradingError::ConfigError("Invalid TRADING_PORT value".to_string()))?;
        }

        if let Ok(ws_port) = std::env::var("TRADING_WS_PORT") {
            self.server.ws_port = ws_port.parse().map_err(|_| {
                TradingError::ConfigError("Invalid TRADING_WS_PORT value".to_string())
            })?;
        }

        if let Ok(data_dir) = std::env::var("TRADING_DATA_DIR") {
            self.storage.data_dir = PathBuf::from(data_dir);
        }

        if let Ok(log_level) = std::env::var("TRADING_LOG_LEVEL") {
            self.monitoring.log_level = log_level;
        }

        if let Ok(api_key) = std::env::var("BINANCE_API_KEY") {
            self.binance.api_key = Some(api_key);
        }

        if let Ok(api_secret) = std::env::var("BINANCE_API_SECRET") {
            self.binance.api_secret = Some(api_secret);
        }

        if let Ok(spot_api_base_url) = std::env::var("BINANCE_SPOT_API_BASE_URL") {
            self.binance.spot_api_base_url = spot_api_base_url;
        }

        if let Ok(admin_token) = std::env::var("TRADING_ADMIN_TOKEN") {
            if !admin_token.trim().is_empty() {
                self.security.admin_token = Some(admin_token);
            }
        }

        if let Ok(metrics_token) = std::env::var("TRADING_METRICS_TOKEN") {
            if !metrics_token.trim().is_empty() {
                self.security.metrics_token = Some(metrics_token);
            }
        }

        if let Ok(allow_http) = std::env::var("TRADING_ALLOW_INSECURE_HTTP") {
            let value = allow_http.to_lowercase();
            self.security.allow_insecure_http = matches!(value.as_str(), "1" | "true" | "yes");
        }

        if let Ok(cert_path) = std::env::var("TRADING_TLS_CERT_PATH") {
            if !cert_path.is_empty() {
                self.security.tls_cert_path = Some(PathBuf::from(cert_path));
            }
        }

        if let Ok(key_path) = std::env::var("TRADING_TLS_KEY_PATH") {
            if !key_path.is_empty() {
                self.security.tls_key_path = Some(PathBuf::from(key_path));
            }
        }

        Ok(())
    }

    /// Validate configuration
    pub fn validate(&self) -> Result<()> {
        // Validate ports
        if self.server.port == self.server.ws_port {
            return Err(TradingError::ConfigError(
                "Server port and WebSocket port must be different".to_string(),
            ));
        }
        if self.server.ws_lag_disconnect_threshold == 0 {
            return Err(TradingError::ConfigError(
                "server.ws_lag_disconnect_threshold must be greater than 0".to_string(),
            ));
        }
        if self.security.tls_cert_path.is_some() ^ self.security.tls_key_path.is_some() {
            return Err(TradingError::ConfigError(
                "Both security.tls_cert_path and security.tls_key_path must be set together"
                    .to_string(),
            ));
        }

        let tls_enabled =
            self.security.tls_cert_path.is_some() && self.security.tls_key_path.is_some();
        if tls_enabled {
            if let Some(cert_path) = &self.security.tls_cert_path {
                if !cert_path.exists() {
                    return Err(TradingError::ConfigError(format!(
                        "TLS certificate path does not exist: {}",
                        cert_path.display()
                    )));
                }
            }
            if let Some(key_path) = &self.security.tls_key_path {
                if !key_path.exists() {
                    return Err(TradingError::ConfigError(format!(
                        "TLS key path does not exist: {}",
                        key_path.display()
                    )));
                }
            }
        }

        if !is_loopback_host(&self.server.host)
            && !self.security.allow_insecure_http
            && !tls_enabled
        {
            return Err(TradingError::ConfigError(
                "Refusing to bind to a non-loopback address without TLS. Configure security.tls_cert_path/security.tls_key_path or set security.allow_insecure_http=true only when a reverse proxy terminates TLS.".to_string(),
            ));
        }

        // Validate storage
        if self.storage.compression_level > 9 {
            return Err(TradingError::ConfigError(
                "Compression level must be between 0 and 9".to_string(),
            ));
        }

        if self.storage.buffer_size == 0 {
            return Err(TradingError::ConfigError(
                "Buffer size must be greater than 0".to_string(),
            ));
        }

        if self.storage.flush_interval_secs == 0 {
            return Err(TradingError::ConfigError(
                "Flush interval must be greater than 0".to_string(),
            ));
        }

        // Validate performance
        if self.performance.worker_threads == 0 {
            return Err(TradingError::ConfigError(
                "Worker threads must be greater than 0".to_string(),
            ));
        }

        if self.performance.memory_limit_mb < 50 {
            return Err(TradingError::ConfigError(
                "Memory limit must be at least 50MB".to_string(),
            ));
        }

        // Validate trading
        if self.trading.candle_interval_secs == 0 {
            return Err(TradingError::ConfigError(
                "Candle interval must be greater than 0".to_string(),
            ));
        }

        if self.trading.book_balance_range_pct <= 0.0 || self.trading.book_balance_range_pct > 100.0
        {
            return Err(TradingError::ConfigError(
                "Book balance range must be between 0 and 100 percent".to_string(),
            ));
        }

        if self.data_management.enable_daily_reconciliation {
            let _ =
                NaiveTime::parse_from_str(&self.data_management.daily_publish_time_utc, "%H:%M")
                    .map_err(|_| {
                        TradingError::ConfigError(
                            "data_management.daily_publish_time_utc must be HH:MM (24h)"
                                .to_string(),
                        )
                    })?;

            if self.data_management.publish_grace_minutes > 180 {
                return Err(TradingError::ConfigError(
                    "data_management.publish_grace_minutes must be <= 180".to_string(),
                ));
            }
        }

        Ok(())
    }

    /// Save configuration to file
    pub fn save(&self, path: &str) -> Result<()> {
        let contents = toml::to_string_pretty(self)
            .map_err(|e| TradingError::ConfigError(format!("Failed to serialize config: {}", e)))?;

        std::fs::write(path, contents).map_err(|e| TradingError::StorageError(e))?;

        Ok(())
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "localhost")
}

/// Generate a default configuration file
pub fn generate_default_config(path: &str) -> Result<()> {
    let config = Config::default();
    config.save(path)?;
    tracing::info!("Generated default configuration at {}", path);
    Ok(())
}
