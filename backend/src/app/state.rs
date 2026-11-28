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

use chrono::NaiveTime;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};

use crate::{
    circuit_breaker::{CircuitBreaker, CircuitBreakerConfig},
    config::Config,
    error::{self, Result},
    exchanges::binance::history::{HistoricalDataFetcher, MarketKind},
    health::HealthManager,
    indicators::{
        candles::{EnhancedCandlestickBuilder, IndicatorConfig},
        open_interest_profile::OpenInterestProfile,
    },
    metrics::MetricsCollector,
    rate_limiter::RateLimiterManager,
    storage::checkpoints as indicator_state,
    storage::minute_buffer::MinuteHistory,
    storage::{DataStorage, StorageSettings},
};

use super::runtime::current_unix_time_ms;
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
        weekly_session_start_utc,
    };
    let mut builder = EnhancedCandlestickBuilder::with_config(
        config.trading.candle_interval_secs,
        &indicator_config,
    );
    let checkpoint_path = indicator_state::checkpoint_path(&config.storage.data_dir);
    match indicator_state::load(&checkpoint_path) {
        Ok(Some(checkpoint)) => {
            if builder.restore_indicators(&checkpoint, current_unix_time_ms()) {
                tracing::info!(
                    path = %checkpoint_path.display(),
                    session_start_ms = checkpoint.session_start_ms,
                    "restored cumulative indicator state"
                );
            } else {
                tracing::warn!(
                    path = %checkpoint_path.display(),
                    "ignored expired or invalid indicator checkpoint"
                );
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(
            path = %checkpoint_path.display(),
            %error,
            "could not load indicator checkpoint; starting a fresh session"
        ),
    }
    Ok(builder)
}

#[derive(Clone)]
pub(super) struct AppContext {
    pub(super) config: Config,
    pub(super) research: crate::research::Research,
    pub(super) orderbook: crate::orderbook::Hub,
    pub(super) metrics: Arc<MetricsCollector>,
    pub(super) storage: Arc<Mutex<DataStorage>>,
    pub(super) futures_storage: Arc<Mutex<DataStorage>>,
    pub(super) health_manager: Arc<HealthManager>,
    pub(super) rate_limiter: Arc<RateLimiterManager>,
    pub(super) binance_api_breaker: Arc<CircuitBreaker>,
    pub(super) spot_fetcher: Arc<HistoricalDataFetcher>,
    pub(super) futures_fetcher: Arc<HistoricalDataFetcher>,
    pub(super) builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub(super) buffer: Arc<Mutex<MinuteHistory>>,
    pub(super) live_tx: broadcast::Sender<String>,
    pub(super) open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
}

use super::{
    lifecycle::TaskSupervisor,
    market::{DailyReconciliationSettings, MarketContext, MarketContextArgs},
};
use crate::ingestion::aggregation::MarketAggregator;
impl AppContext {
    pub(super) fn market_context(&self, tasks: &TaskSupervisor) -> Arc<MarketContext> {
        let daily_settings = DailyReconciliationSettings::from_config(&self.config.data_management);
        let market_aggregator = Arc::new(Mutex::new(MarketAggregator::new(
            self.config.aggregation.stale_after_secs,
            self.config.aggregation.open_interest_stale_after_secs,
        )));

        Arc::new(MarketContext::new(MarketContextArgs {
            research: self.research.clone(),
            orderbook: self.orderbook.clone(),
            builder: self.builder.clone(),
            buffer: self.buffer.clone(),
            storage: self.storage.clone(),
            futures_storage: self.futures_storage.clone(),
            live_tx: self.live_tx.clone(),
            open_interest_profile: self.open_interest_profile.clone(),
            metrics: self.metrics.clone(),
            health: self.health_manager.clone(),
            api_breaker: self.binance_api_breaker.clone(),
            rate_limiter: self.rate_limiter.clone(),
            spot_fetcher: self.spot_fetcher.clone(),
            futures_fetcher: self.futures_fetcher.clone(),
            market_aggregator,
            binance: self.config.binance.clone(),
            aggregation: self.config.aggregation.clone(),
            persist_raw_trades: self.config.storage.persist_raw_trades,
            daily_reconciliation_settings: daily_settings,
            pipeline_buffer_size: self.config.performance.channel_buffer_size,
            tasks: tasks.clone(),
            shutdown_rx: tasks.subscribe(),
        }))
    }

    pub(super) fn for_instrument(
        config: &Config,
        instrument: crate::domain::Instrument,
    ) -> Result<Self> {
        let mut config = config.clone();
        config.binance.symbol = instrument.symbol().into();
        config.storage.data_dir = config.storage.market_directory(instrument);
        if instrument != crate::domain::Instrument::Bitcoin {
            config.trading.open_interest_profile_bin_size = instrument.profile_bin_size();
        }
        Self::new(config, Arc::new(MetricsCollector::new()))
    }

    pub(super) fn new(config: Config, metrics: Arc<MetricsCollector>) -> Result<Self> {
        let storage_settings = StorageSettings {
            buffer_size: config.storage.buffer_size,
            flush_interval_secs: config.storage.flush_interval_secs,
            fsync_on_flush: config.storage.fsync_on_flush,
        };

        let mut data_storage =
            DataStorage::new(&config.storage.data_dir, storage_settings.clone())?;
        data_storage.set_metrics(metrics.clone());
        let storage = Arc::new(Mutex::new(data_storage));

        let futures_storage = Arc::new(Mutex::new(DataStorage::new(
            config.storage.data_dir.join("futures_trades"),
            storage_settings,
        )?));
        let session_time =
            NaiveTime::parse_from_str(&config.trading.vwap_session_start_utc, "%H:%M").map_err(
                |_| {
                    error::TradingError::ConfigError(
                        "trading.vwap_session_start_utc must be HH:MM (24h)".to_string(),
                    )
                },
            )?;
        let open_interest_profile = Arc::new(Mutex::new(OpenInterestProfile::new(
            config.trading.open_interest_profile_bin_size,
            config.trading.open_interest_profile_value_area_pct,
            session_time,
        )));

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
        let buffer = Arc::new(Mutex::new(MinuteHistory::new()));
        let (live_tx, _) = broadcast::channel(config.performance.channel_buffer_size);

        let research =
            crate::research::Research::open(&config.storage.data_dir, &config.binance.symbol)
                .map_err(error::TradingError::SystemError)?;
        let mut orderbook = crate::orderbook::Hub::new(
            &config.storage.data_dir,
            &config.binance.symbol,
            config.orderbook.clone(),
        );
        orderbook.health = Some(health_manager.clone());
        Ok(Self {
            config,
            research,
            orderbook,
            metrics,
            storage,
            futures_storage,
            health_manager,
            rate_limiter,
            binance_api_breaker,
            spot_fetcher,
            futures_fetcher,
            builder,
            buffer,
            live_tx,
            open_interest_profile,
        })
    }
}
