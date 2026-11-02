//! Dependencies shared by ingestion and historical reconstruction.
use crate::{
    circuit_breaker::CircuitBreaker,
    config::{AggregationConfig, BinanceConfig, DataManagementConfig},
    exchanges::binance::history::HistoricalDataFetcher,
    indicators::{candles::EnhancedCandlestickBuilder, open_interest_profile::OpenInterestProfile},
    ingestion::aggregation::MarketAggregator,
    metrics::MetricsCollector,
    rate_limiter::RateLimiterManager,
    storage::{minute_buffer::MinuteHistory, DataStorage},
};
use chrono::{NaiveDate, NaiveTime};
use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Arc,
};
use tokio::sync::{broadcast, watch, Mutex};
/// Resources retained when the selected chart changes.
#[derive(Clone)]
pub struct MarketState {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<MinuteHistory>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub last_daily_backfill: Arc<Mutex<Option<NaiveDate>>>,
}
/// Fresh observations, connection bookkeeping and task ownership for one selection.
pub struct CollectionSession {
    pub market_aggregator: Arc<Mutex<MarketAggregator>>,
    pub daily_reconciliation_task_started: AtomicBool,
    pub tasks: super::lifecycle::TaskSupervisor,
    pub shutdown_rx: watch::Receiver<bool>,
    pub last_open_interest_ts: AtomicU64,
    pub last_spot_ping_ts: AtomicU64,
    pub last_spot_pong_ts: AtomicU64,
    pub last_futures_ping_ts: AtomicU64,
    pub last_futures_pong_ts: AtomicU64,
    pub last_open_interest_backfill_ts: AtomicU64,
}
/// Publishing needs a channel, not access to exchange connections or mutable indicators.
#[derive(Clone)]
pub struct MarketPublisher {
    pub live_tx: broadcast::Sender<String>,
}
impl MarketPublisher {
    pub fn send(&self, message: &crate::api::protocol::WebSocketMessage) {
        match message.to_json() {
            Ok(json) => {
                let _ = self.live_tx.send(json);
            }
            Err(error) => tracing::error!(%error, "cannot serialize chart update"),
        }
    }
}
pub struct MarketContext {
    pub state: MarketState,
    pub session: CollectionSession,
    pub publisher: MarketPublisher,
    pub metrics: Arc<MetricsCollector>,
    pub health: Arc<crate::health::HealthManager>,
    pub api_breaker: Arc<CircuitBreaker>,
    pub rate_limiter: Arc<RateLimiterManager>,
    pub spot_fetcher: Arc<HistoricalDataFetcher>,
    pub futures_fetcher: Arc<HistoricalDataFetcher>,
    pub binance: BinanceConfig,
    pub aggregation: AggregationConfig,
    pub persist_raw_trades: bool,
    pub daily_reconciliation_settings: DailyReconciliationSettings,
    pub pipeline_buffer_size: usize,
}

/// Dependencies and settings required to construct the shared market context.
/// Keeping these named makes wiring changes explicit and avoids positional-argument mistakes.
pub struct MarketContextArgs {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<MinuteHistory>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub live_tx: broadcast::Sender<String>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub metrics: Arc<MetricsCollector>,
    pub health: Arc<crate::health::HealthManager>,
    pub api_breaker: Arc<CircuitBreaker>,
    pub rate_limiter: Arc<RateLimiterManager>,
    pub spot_fetcher: Arc<HistoricalDataFetcher>,
    pub futures_fetcher: Arc<HistoricalDataFetcher>,
    pub market_aggregator: Arc<Mutex<MarketAggregator>>,
    pub binance: BinanceConfig,
    pub aggregation: AggregationConfig,
    pub persist_raw_trades: bool,
    pub daily_reconciliation_settings: DailyReconciliationSettings,
    pub pipeline_buffer_size: usize,
    pub tasks: super::lifecycle::TaskSupervisor,
    pub shutdown_rx: watch::Receiver<bool>,
}

#[derive(Clone, Debug)]
pub struct DailyReconciliationSettings {
    pub enabled: bool,
    pub indicator_backfill_enabled: bool,
    pub publish_time_utc: NaiveTime,
    pub grace_minutes: u32,
}

impl DailyReconciliationSettings {
    pub fn from_config(config: &DataManagementConfig) -> Self {
        let publish_time = NaiveTime::parse_from_str(&config.daily_publish_time_utc, "%H:%M")
            .unwrap_or_else(|_| {
                // Fallback to 10:00 if parsing fails; validation should catch earlier
                NaiveTime::from_hms_opt(10, 0, 0).unwrap()
            });

        Self {
            enabled: config.enable_daily_reconciliation,
            indicator_backfill_enabled: config.enable_indicator_backfill,
            publish_time_utc: publish_time,
            grace_minutes: config.publish_grace_minutes,
        }
    }
}

impl MarketContext {
    /// Start a fresh live session while retaining the market's saved chart and storage state.
    pub(crate) fn collection_session(&self, tasks: &super::lifecycle::TaskSupervisor) -> Self {
        let mut session = Self::new(MarketContextArgs {
            builder: self.state.builder.clone(),
            buffer: self.state.buffer.clone(),
            storage: self.state.storage.clone(),
            futures_storage: self.state.futures_storage.clone(),
            live_tx: self.publisher.live_tx.clone(),
            open_interest_profile: self.state.open_interest_profile.clone(),
            metrics: self.metrics.clone(),
            health: self.health.clone(),
            api_breaker: self.api_breaker.clone(),
            rate_limiter: self.rate_limiter.clone(),
            spot_fetcher: self.spot_fetcher.clone(),
            futures_fetcher: self.futures_fetcher.clone(),
            // Do not publish cached live quotes/OI as fresh after returning to a chart.
            market_aggregator: Arc::new(Mutex::new(MarketAggregator::new(
                self.aggregation.stale_after_secs,
                self.aggregation.open_interest_stale_after_secs,
            ))),
            binance: self.binance.clone(),
            aggregation: self.aggregation.clone(),
            persist_raw_trades: self.persist_raw_trades,
            daily_reconciliation_settings: self.daily_reconciliation_settings.clone(),
            pipeline_buffer_size: self.pipeline_buffer_size,
            tasks: tasks.clone(),
            shutdown_rx: tasks.subscribe(),
        });
        session.state.last_daily_backfill = self.state.last_daily_backfill.clone();
        session
    }

    pub fn new(args: MarketContextArgs) -> Self {
        let MarketContextArgs {
            builder,
            buffer,
            storage,
            futures_storage,
            live_tx,
            open_interest_profile,
            metrics,
            health,
            api_breaker,
            rate_limiter,
            spot_fetcher,
            futures_fetcher,
            market_aggregator,
            binance,
            aggregation,
            persist_raw_trades,
            daily_reconciliation_settings,
            pipeline_buffer_size,
            tasks,
            shutdown_rx,
        } = args;
        Self {
            state: MarketState {
                builder,
                buffer,
                storage,
                futures_storage,
                open_interest_profile,
                last_daily_backfill: Arc::new(Mutex::new(None)),
            },
            session: CollectionSession {
                market_aggregator,
                daily_reconciliation_task_started: AtomicBool::new(false),
                tasks,
                shutdown_rx,
                last_open_interest_ts: AtomicU64::new(0),
                last_spot_ping_ts: AtomicU64::new(0),
                last_spot_pong_ts: AtomicU64::new(0),
                last_futures_ping_ts: AtomicU64::new(0),
                last_futures_pong_ts: AtomicU64::new(0),
                last_open_interest_backfill_ts: AtomicU64::new(0),
            },
            publisher: MarketPublisher { live_tx },
            metrics,
            health,
            api_breaker,
            rate_limiter,
            spot_fetcher,
            futures_fetcher,
            binance,
            aggregation,
            persist_raw_trades,
            daily_reconciliation_settings,
            pipeline_buffer_size,
        }
    }
}
