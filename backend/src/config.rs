use crate::error::{Result, TradingError};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::path::PathBuf;

fn default_binance_rest_request_timeout_secs() -> u64 {
    30
}

fn default_markets() -> Vec<crate::domain::Instrument> {
    crate::domain::Instrument::ALL.to_vec()
}

const fn default_true() -> bool {
    true
}

/// Main configuration for the trading backend
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Markets collected concurrently; Bitcoin keeps its existing storage directory.
    #[serde(default = "default_markets")]
    pub markets: Vec<crate::domain::Instrument>,
    #[serde(default)]
    pub collection: CollectionConfig,
    #[serde(default)]
    pub orderbook: crate::orderbook::Config,
    pub server: ServerConfig,
    pub binance: BinanceConfig,
    #[serde(default)]
    pub aggregation: AggregationConfig,
    pub storage: StorageConfig,
    pub performance: PerformanceConfig,
    pub monitoring: MonitoringConfig,
    pub security: SecurityConfig,
    pub trading: TradingConfig,
    pub data_management: DataManagementConfig,
}

/// Live subscriptions are independent of chart connections in service mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CollectionConfig {
    pub mode: CollectionMode,
    pub instruments: Vec<crate::domain::Instrument>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionMode {
    Service,
    OnDemand,
}
impl Default for CollectionConfig {
    fn default() -> Self {
        Self {
            mode: CollectionMode::Service,
            instruments: vec![crate::domain::Instrument::Bitcoin],
        }
    }
}
impl CollectionConfig {
    pub fn set_instruments(&mut self, value: &str) -> Result<()> {
        self.instruments = value
            .split(',')
            .map(|symbol| {
                crate::domain::Instrument::from_symbol(symbol.trim()).ok_or_else(|| {
                    TradingError::ConfigError(format!(
                        "unsupported collection instrument: {symbol}"
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(())
    }
}

/// Public multi-exchange market-data aggregation settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AggregationConfig {
    pub stale_after_secs: u64,
    pub open_interest_stale_after_secs: u64,
    pub publish_interval_ms: u64,
    pub reconnect_delay_ms: u64,
    pub max_reconnect_delay_ms: u64,
    pub reconnect_backoff_factor: f64,
    pub reconnect_reset_after_secs: u64,
    pub bybit_spot_ws_url: String,
    pub bybit_perp_ws_url: String,
    pub coinbase_spot_ws_url: String,
    pub deribit_ws_url: String,
    pub kraken_spot_ws_url: String,
    pub kraken_perp_ws_url: String,
    pub deribit_ticker_url: String,
    pub kraken_ticker_url: String,
    pub okx_ws_url: String,
    pub hyperliquid_ws_url: String,
    pub hyperliquid_api_url: String,
    /// Stable Hyperliquid spot asset id used only when metadata discovery is unavailable.
    pub hyperliquid_btc_spot_coin: String,
}

impl Default for AggregationConfig {
    fn default() -> Self {
        Self {
            stale_after_secs: 15,
            open_interest_stale_after_secs: 120,
            publish_interval_ms: 1_000,
            reconnect_delay_ms: 1_000,
            max_reconnect_delay_ms: 60_000,
            reconnect_backoff_factor: 2.0,
            reconnect_reset_after_secs: 300,
            bybit_spot_ws_url: "wss://stream.bybit.com/v5/public/spot".to_string(),
            bybit_perp_ws_url: "wss://stream.bybit.com/v5/public/linear".to_string(),
            coinbase_spot_ws_url: "wss://ws-feed.exchange.coinbase.com".into(),
            deribit_ws_url: "wss://www.deribit.com/ws/api/v2".into(),
            kraken_spot_ws_url: "wss://ws.kraken.com/v2".into(),
            kraken_perp_ws_url: "wss://uws.kraken.com/v2/public".into(),
            deribit_ticker_url: "https://www.deribit.com/api/v2/public/ticker".into(),
            kraken_ticker_url: "https://futures.kraken.com/derivatives/api/v3/tickers".into(),
            okx_ws_url: "wss://ws.okx.com/ws/v5/public".to_string(),
            hyperliquid_ws_url: "wss://api.hyperliquid.xyz/ws".to_string(),
            hyperliquid_api_url: "https://api.hyperliquid.xyz/info".to_string(),
            hyperliquid_btc_spot_coin: "@142".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub ws_port: u16,
    // Accept the retired option in existing files without keeping it in emitted configuration.
    #[serde(default, rename = "ws_lag_disconnect_threshold", skip_serializing)]
    _legacy_ws_lag_disconnect_threshold: Option<serde::de::IgnoredAny>,
    /// Optional compiled frontend directory served by the API listener.
    #[serde(default)]
    pub frontend_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinanceConfig {
    pub symbol: String,
    pub spot_ws_url: String,
    pub futures_ws_url: String,
    pub spot_api_base_url: String,
    pub api_base_url: String,
    pub reconnect_delay_ms: u64,
    pub max_reconnect_delay_ms: u64,
    pub heartbeat_interval_secs: u64,
    pub reconnect_backoff_factor: f64,
    pub reconnect_reset_after_secs: u64,
    pub connection_timeout_secs: u64,
    #[serde(default = "default_binance_rest_request_timeout_secs")]
    pub rest_request_timeout_secs: u64,
    pub pong_timeout_secs: u64,
    pub max_backfill_window_ms: u64,
}

impl BinanceConfig {
    pub fn instrument(&self) -> crate::domain::Instrument {
        crate::domain::Instrument::from_symbol(&self.symbol).expect("validated market symbol")
    }

    #[must_use]
    pub fn spot_stream_url(&self) -> String {
        self.spot_ws_url
            .replace("{symbol}", &self.symbol.to_ascii_lowercase())
    }

    #[must_use]
    pub fn futures_stream_url(&self) -> String {
        self.futures_ws_url
            .replace("{symbol}", &self.symbol.to_ascii_lowercase())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    pub data_dir: PathBuf,
    pub buffer_size: usize,
    pub flush_interval_secs: u64,
    pub fsync_on_flush: bool,
    /// Retain every Binance spot and futures trade in addition to minute analytics.
    #[serde(default = "default_true")]
    pub persist_raw_trades: bool,
}

impl StorageConfig {
    pub(crate) fn market_directory(
        &self,
        instrument: crate::domain::Instrument,
    ) -> std::path::PathBuf {
        if instrument == crate::domain::Instrument::Bitcoin {
            self.data_dir.clone()
        } else {
            self.data_dir.join("markets").join(instrument.symbol())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceConfig {
    pub channel_buffer_size: usize,
    /// Whole-process RSS warning threshold in MiB; does not cap or reserve RAM.
    pub memory_limit_mb: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitoringConfig {
    pub metrics_enabled: bool,
    pub metrics_port: u16,
    pub health_check_interval_secs: u64,
    pub log_level: String,
    pub log_format: LogFormat,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
pub struct TradingConfig {
    pub candle_interval_secs: u64,
    pub vwap_session_start_utc: String,
    pub open_interest_profile_bin_size: f64,
    pub open_interest_profile_value_area_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataManagementConfig {
    /// Download and validate the trailing fourteen days of aggregate indicator history.
    #[serde(default = "default_true")]
    pub enable_indicator_backfill: bool,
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
            markets: default_markets(),
            collection: CollectionConfig::default(),
            orderbook: crate::orderbook::Config::default(),
            server: ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 3000,
                ws_port: 3001,
                _legacy_ws_lag_disconnect_threshold: None,
                frontend_dir: None,
            },
            binance: BinanceConfig {
                symbol: "BTCUSDT".to_string(),
                spot_ws_url: "wss://stream.binance.com:9443/stream?streams={symbol}@trade"
                    .to_string(),
                futures_ws_url: "wss://fstream.binance.com/stream?streams={symbol}@trade"
                    .to_string(),
                spot_api_base_url: "https://api.binance.com".to_string(),
                api_base_url: "https://fapi.binance.com".to_string(),
                reconnect_delay_ms: 500,
                max_reconnect_delay_ms: 30000,
                heartbeat_interval_secs: 60,
                reconnect_backoff_factor: 2.0,
                reconnect_reset_after_secs: 600,
                connection_timeout_secs: 30,
                rest_request_timeout_secs: default_binance_rest_request_timeout_secs(),
                pong_timeout_secs: 10,
                max_backfill_window_ms: 3_600_000,
            },
            aggregation: AggregationConfig::default(),
            storage: StorageConfig {
                data_dir: PathBuf::from("trade_data"),
                buffer_size: 8192,
                flush_interval_secs: 5,
                fsync_on_flush: false,
                persist_raw_trades: true,
            },
            performance: PerformanceConfig {
                channel_buffer_size: 8192,
                memory_limit_mb: 8192, // Desktop process-RSS warning threshold, in MiB
            },
            monitoring: MonitoringConfig {
                metrics_enabled: true,
                metrics_port: 9090,
                health_check_interval_secs: 60,
                log_level: "info".to_string(),
                log_format: LogFormat::Compact,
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
                vwap_session_start_utc: "13:30".to_string(), // NY opening
                open_interest_profile_bin_size: 50.0,
                open_interest_profile_value_area_pct: 70.0,
            },
            data_management: DataManagementConfig {
                enable_indicator_backfill: true,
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
        let contents = std::fs::read_to_string(path).map_err(TradingError::StorageError)?;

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

        if let Ok(frontend_dir) = std::env::var("TRADING_FRONTEND_DIR") {
            self.server.frontend_dir = if frontend_dir.trim().is_empty() {
                None
            } else {
                Some(PathBuf::from(frontend_dir))
            };
        }

        if let Ok(log_level) = std::env::var("TRADING_LOG_LEVEL") {
            self.monitoring.log_level = log_level;
        }

        if let Ok(spot_api_base_url) = std::env::var("BINANCE_SPOT_API_BASE_URL") {
            self.binance.spot_api_base_url = spot_api_base_url;
        }
        if let Ok(futures_api_base_url) = std::env::var("BINANCE_FUTURES_API_BASE_URL") {
            self.binance.api_base_url = futures_api_base_url;
        }
        if let Ok(symbol) = std::env::var("BINANCE_SYMBOL") {
            self.binance.symbol = symbol;
        }
        if let Ok(spot_ws_url) = std::env::var("BINANCE_SPOT_WS_URL") {
            self.binance.spot_ws_url = spot_ws_url;
        }
        if let Ok(futures_ws_url) = std::env::var("BINANCE_FUTURES_WS_URL") {
            self.binance.futures_ws_url = futures_ws_url;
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
        if self.markets.is_empty()
            || self
                .markets
                .iter()
                .enumerate()
                .any(|(i, market)| self.markets[..i].contains(market))
            || !self
                .markets
                .iter()
                .any(|market| market.symbol() == self.binance.symbol)
        {
            return Err(TradingError::ConfigError(
                "markets must be unique, nonempty and include binance.symbol".into(),
            ));
        }

        if self.collection.mode == CollectionMode::Service && self.collection.instruments.is_empty()
        {
            return Err(TradingError::ConfigError(
                "collection.instruments must not be empty in service mode".into(),
            ));
        }
        for (i, instrument) in self.collection.instruments.iter().enumerate() {
            if !self.markets.contains(instrument)
                || self.collection.instruments[..i].contains(instrument)
            {
                return Err(TradingError::ConfigError(
                    "collection.instruments must be unique configured markets".into(),
                ));
            }
        }
        // Validate ports
        if self.server.port == self.server.ws_port {
            return Err(TradingError::ConfigError(
                "Server port and WebSocket port must be different".to_string(),
            ));
        }

        if self.security.tls_cert_path.is_some() ^ self.security.tls_key_path.is_some() {
            return Err(TradingError::ConfigError(
                "Both security.tls_cert_path and security.tls_key_path must be set together"
                    .to_string(),
            ));
        }
        for (name, token) in [
            ("security.admin_token", &self.security.admin_token),
            ("security.metrics_token", &self.security.metrics_token),
        ] {
            if token.as_ref().is_some_and(|value| value.trim().is_empty()) {
                return Err(TradingError::ConfigError(format!(
                    "{name} must be omitted or contain a non-empty token"
                )));
            }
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

        if self.binance.symbol.trim().is_empty()
            || !self
                .binance
                .symbol
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
        {
            return Err(TradingError::ConfigError(
                "binance.symbol must contain only ASCII letters and digits".to_string(),
            ));
        }
        for (name, url) in [
            ("binance.spot_ws_url", &self.binance.spot_ws_url),
            ("binance.futures_ws_url", &self.binance.futures_ws_url),
        ] {
            if !url.starts_with("wss://") && !url.starts_with("ws://") {
                return Err(TradingError::ConfigError(format!(
                    "{name} must use ws:// or wss://"
                )));
            }
            if !url.contains("{symbol}") {
                return Err(TradingError::ConfigError(format!(
                    "{name} must contain the {{symbol}} placeholder"
                )));
            }
        }
        for (name, url) in [
            ("binance.spot_api_base_url", &self.binance.spot_api_base_url),
            ("binance.api_base_url", &self.binance.api_base_url),
        ] {
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return Err(TradingError::ConfigError(format!(
                    "{name} must use http:// or https://"
                )));
            }
        }
        if self.binance.reconnect_delay_ms == 0
            || self.binance.max_reconnect_delay_ms < self.binance.reconnect_delay_ms
            || self.binance.reconnect_backoff_factor < 1.0
            || self.binance.heartbeat_interval_secs == 0
            || self.binance.connection_timeout_secs == 0
            || self.binance.rest_request_timeout_secs == 0
            || self.binance.pong_timeout_secs == 0
            || self.binance.max_backfill_window_ms == 0
        {
            return Err(TradingError::ConfigError(
                "Binance reconnect, heartbeat, timeout, and backfill settings must be positive and internally consistent".to_string(),
            ));
        }
        if self.aggregation.stale_after_secs == 0
            || self.aggregation.open_interest_stale_after_secs < self.aggregation.stale_after_secs
            || self.aggregation.publish_interval_ms == 0
            || self.aggregation.reconnect_delay_ms == 0
            || self.aggregation.max_reconnect_delay_ms < self.aggregation.reconnect_delay_ms
            || self.aggregation.reconnect_backoff_factor < 1.0
            || self.aggregation.reconnect_reset_after_secs == 0
        {
            return Err(TradingError::ConfigError(
                "aggregation windows, freshness limits, publish interval, and reconnect backoff settings must be positive and internally consistent".to_string(),
            ));
        }
        for (name, url) in [
            (
                "aggregation.bybit_spot_ws_url",
                &self.aggregation.bybit_spot_ws_url,
            ),
            (
                "aggregation.bybit_perp_ws_url",
                &self.aggregation.bybit_perp_ws_url,
            ),
            (
                "aggregation.coinbase_spot_ws_url",
                &self.aggregation.coinbase_spot_ws_url,
            ),
            (
                "aggregation.deribit_ws_url",
                &self.aggregation.deribit_ws_url,
            ),
            (
                "aggregation.kraken_spot_ws_url",
                &self.aggregation.kraken_spot_ws_url,
            ),
            (
                "aggregation.kraken_perp_ws_url",
                &self.aggregation.kraken_perp_ws_url,
            ),
            ("aggregation.okx_ws_url", &self.aggregation.okx_ws_url),
            (
                "aggregation.hyperliquid_ws_url",
                &self.aggregation.hyperliquid_ws_url,
            ),
        ] {
            if !url.starts_with("wss://") && !url.starts_with("ws://") {
                return Err(TradingError::ConfigError(format!(
                    "{name} must use ws:// or wss://"
                )));
            }
        }
        for (name, url) in [
            ("hyperliquid_api_url", &self.aggregation.hyperliquid_api_url),
            ("kraken_ticker_url", &self.aggregation.kraken_ticker_url),
            ("deribit_ticker_url", &self.aggregation.deribit_ticker_url),
        ] {
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return Err(TradingError::ConfigError(format!(
                    "aggregation.{name} must use http:// or https://"
                )));
            }
        }
        if self.aggregation.hyperliquid_btc_spot_coin.trim().is_empty() {
            return Err(TradingError::ConfigError(
                "aggregation.hyperliquid_btc_spot_coin must not be empty".to_string(),
            ));
        }

        // Validate performance
        if self.performance.memory_limit_mb < 50 {
            return Err(TradingError::ConfigError(
                "Memory alert threshold must be at least 50MB".to_string(),
            ));
        }

        // Validate trading
        if self.trading.candle_interval_secs == 0 {
            return Err(TradingError::ConfigError(
                "Candle interval must be greater than 0".to_string(),
            ));
        }
        let _ = NaiveTime::parse_from_str(&self.trading.vwap_session_start_utc, "%H:%M").map_err(
            |_| {
                TradingError::ConfigError(
                    "trading.vwap_session_start_utc must be HH:MM (24h)".to_string(),
                )
            },
        )?;

        if !self.trading.open_interest_profile_bin_size.is_finite()
            || self.trading.open_interest_profile_bin_size <= 0.0
            || !self
                .trading
                .open_interest_profile_value_area_pct
                .is_finite()
            || !(1.0..=100.0).contains(&self.trading.open_interest_profile_value_area_pct)
        {
            return Err(TradingError::ConfigError(
                "open-interest-profile bin size must be positive and value-area percentage must be between 1 and 100"
                    .to_string(),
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

        std::fs::write(path, contents).map_err(TradingError::StorageError)?;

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

#[cfg(test)]
mod tests {
    use super::CollectionMode;
    use super::Config;
    use crate::domain::Instrument;

    #[test]
    fn symbol_is_rendered_into_both_stream_templates() {
        let mut config = Config::default();
        config.binance.symbol = "ETHUSDT".to_string();
        assert!(config.binance.spot_stream_url().contains("ethusdt@trade"));
        assert!(config
            .binance
            .futures_stream_url()
            .contains("ethusdt@trade"));
    }

    #[test]
    fn service_defaults_to_btc_and_subscriptions_are_explicit_and_validated() {
        let mut config = Config::default();
        assert_eq!(config.collection.mode, CollectionMode::Service);
        assert_eq!(config.collection.instruments, vec![Instrument::Bitcoin]);
        config
            .collection
            .set_instruments("BTCUSDT,ENAUSDT")
            .unwrap();
        config.validate().unwrap();
        assert!(config.collection.set_instruments("ETHUSDT").is_err());
        config.collection.instruments = vec![Instrument::Bitcoin, Instrument::Bitcoin];
        assert!(config.validate().is_err());
        config.collection.instruments.clear();
        assert!(config.validate().is_err());
    }

    #[test]
    fn websocket_template_without_symbol_is_rejected() {
        let mut config = Config::default();
        config.binance.spot_ws_url = "wss://example.test/stream".to_string();
        assert!(config.validate().is_err());
    }

    #[test]
    fn unknown_configuration_fields_are_rejected() {
        let mut serialized = toml::to_string(&Config::default()).expect("serialize default config");
        serialized.push_str("unknown_setting = true\n");
        assert!(toml::from_str::<Config>(&serialized).is_err());
    }

    #[test]
    fn older_configs_keep_raw_trade_persistence_enabled() {
        let serialized = toml::to_string(&Config::default()).expect("serialize default config");
        let serialized = serialized
            .lines()
            .filter(|line| !line.starts_with("persist_raw_trades ="))
            .collect::<Vec<_>>()
            .join("\n");
        let config = toml::from_str::<Config>(&serialized).expect("parse legacy config");
        assert!(config.storage.persist_raw_trades);
    }

    #[test]
    fn configured_tokens_must_not_be_blank() {
        let mut config = Config::default();
        config.security.admin_token = Some("   ".to_string());
        assert!(config.validate().is_err());
    }
    #[test]
    fn retired_lag_threshold_is_accepted_but_not_emitted() {
        let mut saved = serde_json::to_value(Config::default()).unwrap();
        saved["server"]["ws_lag_disconnect_threshold"] = serde_json::json!(5);
        let restored: Config = serde_json::from_value(saved).unwrap();
        restored.validate().unwrap();
        assert!(serde_json::to_value(restored).unwrap()["server"]
            .get("ws_lag_disconnect_threshold")
            .is_none());
    }
}
