use chrono::{DateTime, Days, Duration as ChronoDuration, NaiveDate, NaiveTime, TimeZone, Utc};
use futures_util::{SinkExt, StreamExt};
use metrics::counter;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::convert::{TryFrom, TryInto};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, watch, Mutex};
use tokio_tungstenite::{tungstenite::protocol::Message, MaybeTlsStream, WebSocketStream};
use tracing::{debug, error, info, warn};

// === Connection Management ===
use super::connection_manager::{current_unix_time, ConnectionManager, ReconnectionConfig};
use super::market_aggregate::{MarketAggregator, MarketKind, NormalizedTrade, Venue};
use super::outbound::{WebSocketMessage, WS_SCHEMA_VERSION};

// === MATH MODULES ===
use crate::math::open_interest_profile::OpenInterestProfile;
use crate::math::rolling_week::RollingWeeklyData;
use crate::math::trades::{EnhancedCandlestickBuilder, TradeType};
use crate::math::types::{HistoricalMinute, MetricSource, TotalData};
use crate::storage::{DataStorage, StoredTrade};

// === Professional Features ===
use crate::circuit_breaker::CircuitBreaker;
use crate::config::{AggregationConfig, BinanceConfig, DataManagementConfig};
use crate::error::{Result, TradingError};
use crate::historical::HistoricalDataFetcher;
use crate::metrics::{MetricsCollector, PerfTimer};
use crate::rate_limiter::RateLimiterManager;
use serde_json::{json, Value};

// === Types ===
#[derive(Debug, Deserialize)]
struct SpotTrade {
    #[serde(rename = "p")]
    price: String,
    #[serde(rename = "q")]
    quantity: String,
    #[serde(rename = "m")]
    is_buyer_maker: bool,
    #[serde(rename = "T")]
    trade_time: u64,
}

#[derive(Debug, Deserialize)]
struct PerpTrade {
    #[serde(rename = "p")]
    price: String,
    #[serde(rename = "q")]
    quantity: String,
    #[serde(rename = "m")]
    is_buyer_maker: bool,
    #[serde(rename = "T")]
    trade_time: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct OpenInterestSample {
    value: f64,
    #[serde(default)]
    price: Option<f64>,
    timestamp_ms: u64,
}

const OPEN_INTEREST_PERIOD_MS: u64 = 5 * 60 * 1_000;
const OPEN_INTEREST_PAGE_LIMIT: u64 = 500;

fn open_interest_page_end(start_time: u64, end_time: u64) -> u64 {
    start_time
        .saturating_add(
            OPEN_INTEREST_PERIOD_MS
                .saturating_mul(OPEN_INTEREST_PAGE_LIMIT)
                .saturating_sub(1),
        )
        .min(end_time)
}

#[derive(Debug, Deserialize)]
struct StreamMessage {
    stream: String,
    data: Value,
}

#[derive(Debug)]
struct Trade {
    price: f64,
    quantity: f64,
    is_buyer_maker: bool,
    timestamp: u64,
}

impl Trade {
    /// Log trade details for debugging
    fn log_details(&self, trade_type: &str) {
        debug!(
            "[{}] Trade: price={:.2}, qty={:.8}, buyer_maker={}, time={}",
            trade_type, self.price, self.quantity, self.is_buyer_maker, self.timestamp
        );
    }

    /// Validate trade data
    fn is_valid(&self) -> bool {
        self.price > 0.0 && self.quantity > 0.0 && self.timestamp > 0
    }
}

#[derive(Debug, Clone, Copy)]
struct TradeIngestPolicy {
    update_connection: bool,
    persist: bool,
    aggregate_trade_metrics: bool,
}

impl TradeIngestPolicy {
    const fn live() -> Self {
        Self {
            update_connection: true,
            persist: true,
            aggregate_trade_metrics: true,
        }
    }

    const fn backfill() -> Self {
        Self {
            update_connection: false,
            persist: true,
            aggregate_trade_metrics: false,
        }
    }
}

enum TradeInput {
    Raw(Value),
    Prepared(Trade, TradeIngestPolicy),
}

struct TradeEnvelope {
    trade: Trade,
    policy: TradeIngestPolicy,
}

#[derive(Clone)]
struct TradePipeline {
    tx: mpsc::Sender<TradeInput>,
}

impl TradePipeline {
    fn try_send_raw(
        &self,
        value: Value,
    ) -> std::result::Result<(), mpsc::error::TrySendError<TradeInput>> {
        self.tx.try_send(TradeInput::Raw(value))
    }

    async fn send_prepared(
        &self,
        trade: Trade,
        policy: TradeIngestPolicy,
    ) -> std::result::Result<(), mpsc::error::SendError<TradeInput>> {
        self.tx.send(TradeInput::Prepared(trade, policy)).await
    }
}

impl TryFrom<SpotTrade> for Trade {
    type Error = TradingError;

    fn try_from(st: SpotTrade) -> Result<Self> {
        let price = st.price.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid spot price: {}", st.price))
        })?;
        let quantity = st.quantity.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid spot quantity: {}", st.quantity))
        })?;

        if price <= 0.0 || quantity <= 0.0 {
            return Err(TradingError::InvalidTradeData(format!(
                "Non-positive spot trade values p={} q={}",
                price, quantity
            )));
        }

        Ok(Self {
            price,
            quantity,
            is_buyer_maker: st.is_buyer_maker,
            timestamp: st.trade_time,
        })
    }
}

impl TryFrom<PerpTrade> for Trade {
    type Error = TradingError;

    fn try_from(pt: PerpTrade) -> Result<Self> {
        let price = pt.price.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid perp price: {}", pt.price))
        })?;
        let quantity = pt.quantity.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid perp quantity: {}", pt.quantity))
        })?;

        if price <= 0.0 || quantity <= 0.0 {
            return Err(TradingError::InvalidTradeData(format!(
                "Non-positive perp trade values p={} q={}",
                price, quantity
            )));
        }

        Ok(Self {
            price,
            quantity,
            is_buyer_maker: pt.is_buyer_maker,
            timestamp: pt.trade_time,
        })
    }
}

// === Shared State ===
pub struct BinanceContext {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub live_tx: broadcast::Sender<String>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub metrics: Arc<MetricsCollector>,
    pub api_breaker: Arc<CircuitBreaker>,
    pub rate_limiter: Arc<RateLimiterManager>,
    pub spot_fetcher: Arc<HistoricalDataFetcher>,
    pub futures_fetcher: Arc<HistoricalDataFetcher>,
    pub market_aggregator: Arc<Mutex<MarketAggregator>>,
    pub binance: BinanceConfig,
    pub aggregation: AggregationConfig,
    pub persist_raw_trades: bool,
    pub daily_reconciliation_settings: DailyReconciliationSettings,
    pub last_daily_backfill: Arc<Mutex<Option<NaiveDate>>>,
    pub daily_backfill_in_progress: Arc<Mutex<bool>>,
    pub daily_reconciliation_task_started: AtomicBool,
    pub pipeline_buffer_size: usize,
    pub shutdown_rx: watch::Receiver<bool>,
    pub last_open_interest_ts: AtomicU64,
    pub last_spot_ping_ts: AtomicU64,
    pub last_spot_pong_ts: AtomicU64,
    pub last_futures_ping_ts: AtomicU64,
    pub last_futures_pong_ts: AtomicU64,
    pub last_open_interest_backfill_ts: AtomicU64,
}

/// Dependencies and settings required to construct the Binance ingestion context.
/// Keeping these named makes wiring changes explicit and avoids positional-argument mistakes.
pub struct BinanceContextArgs {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub live_tx: broadcast::Sender<String>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub metrics: Arc<MetricsCollector>,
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
    pub shutdown_rx: watch::Receiver<bool>,
}

#[derive(Clone, Debug)]
pub struct DailyReconciliationSettings {
    pub enabled: bool,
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
            publish_time_utc: publish_time,
            grace_minutes: config.publish_grace_minutes,
        }
    }
}

impl BinanceContext {
    pub fn new(args: BinanceContextArgs) -> Self {
        let BinanceContextArgs {
            builder,
            buffer,
            storage,
            futures_storage,
            live_tx,
            open_interest_profile,
            metrics,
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
            shutdown_rx,
        } = args;
        Self {
            builder,
            buffer,
            storage,
            futures_storage,
            live_tx,
            open_interest_profile,
            metrics,
            api_breaker,
            rate_limiter,
            spot_fetcher,
            futures_fetcher,
            market_aggregator,
            binance,
            aggregation,
            persist_raw_trades,
            daily_reconciliation_settings,
            last_daily_backfill: Arc::new(Mutex::new(None)),
            daily_backfill_in_progress: Arc::new(Mutex::new(false)),
            daily_reconciliation_task_started: AtomicBool::new(false),
            pipeline_buffer_size,
            shutdown_rx,
            last_open_interest_ts: AtomicU64::new(0),
            last_spot_ping_ts: AtomicU64::new(0),
            last_spot_pong_ts: AtomicU64::new(0),
            last_futures_ping_ts: AtomicU64::new(0),
            last_futures_pong_ts: AtomicU64::new(0),
            last_open_interest_backfill_ts: AtomicU64::new(0),
        }
    }
}

// Rate limiting for broadcasts
const OPEN_INTEREST_STALE_MS: u64 = 120_000;
const STORED_TRADE_GAP_THRESHOLD_MS: u64 = 60_000;

pub(crate) fn wire_time(timestamp: u64) -> u64 {
    if timestamp < 1_000_000_000_000 {
        timestamp.saturating_mul(1000)
    } else {
        timestamp
    }
}

fn reconnection_config(config: &BinanceConfig) -> ReconnectionConfig {
    ReconnectionConfig {
        initial_delay_ms: config.reconnect_delay_ms,
        max_delay_ms: config.max_reconnect_delay_ms,
        backoff_factor: config.reconnect_backoff_factor,
        reset_after_seconds: config.reconnect_reset_after_secs,
        connection_timeout_seconds: config.connection_timeout_secs,
        ping_interval_seconds: config.heartbeat_interval_secs,
        pong_timeout_seconds: config.pong_timeout_secs,
        max_backfill_window_ms: config.max_backfill_window_ms,
    }
}

fn spawn_detached<F>(future: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    drop(tokio::spawn(future));
}
const OPEN_INTEREST_BACKFILL_COOLDOWN_MS: u64 = 120_000;
const OPEN_INTEREST_LOOKBACK_MS: u64 = 2 * 60 * 60 * 1000;
const BACKFILL_CHECK_INTERVAL_SECS: u64 = 30;

#[derive(Debug, Default, PartialEq, Eq)]
struct StoredTradeGapSummary {
    count: usize,
    largest_gap_ms: u64,
}

fn summarize_stored_trade_gaps(trades: &[StoredTrade]) -> StoredTradeGapSummary {
    trades
        .windows(2)
        .fold(StoredTradeGapSummary::default(), |mut summary, pair| {
            let gap_ms = pair[1].timestamp.saturating_sub(pair[0].timestamp);
            if gap_ms > STORED_TRADE_GAP_THRESHOLD_MS {
                summary.count += 1;
                summary.largest_gap_ms = summary.largest_gap_ms.max(gap_ms);
            }
            summary
        })
}

fn is_shutdown(shutdown_rx: &watch::Receiver<bool>) -> bool {
    *shutdown_rx.borrow()
}

fn report_pipeline_closed(ctx: &BinanceContext, pipeline: &str) {
    if !is_shutdown(&ctx.shutdown_rx) {
        error!(pipeline, "market-data pipeline closed unexpectedly");
    }
}

fn pipeline_capacity(ctx: &BinanceContext) -> usize {
    ctx.pipeline_buffer_size.max(1)
}

fn should_attempt_backfill(marker: &AtomicU64, now: u64, cooldown_ms: u64) -> bool {
    let last = marker.load(Ordering::Relaxed);
    if now.saturating_sub(last) < cooldown_ms {
        return false;
    }
    marker.store(now, Ordering::Relaxed);
    true
}

fn clamp_backfill_window(last_ts: u64, now: u64, max_lookback_ms: u64) -> (u64, u64) {
    let mut start = if last_ts == 0 {
        now.saturating_sub(max_lookback_ms)
    } else {
        last_ts.saturating_add(1)
    };
    if now.saturating_sub(start) > max_lookback_ms {
        start = now.saturating_sub(max_lookback_ms);
    }
    (start, now)
}

fn parse_value_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_value_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse::<u64>().ok(),
        _ => None,
    }
}

fn is_non_positive_trade_payload(value: &Value) -> bool {
    let price = value.get("p").and_then(parse_value_f64);
    let quantity = value.get("q").and_then(parse_value_f64);
    matches!((price, quantity), (Some(price), Some(quantity)) if price <= 0.0 || quantity <= 0.0)
}

fn spawn_spot_trade_pipeline(
    ctx: Arc<BinanceContext>,
    connection_manager: Arc<ConnectionManager>,
) -> TradePipeline {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<TradeInput>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let (persisted_tx, mut persisted_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let pipeline = TradePipeline { tx: raw_tx.clone() };

    let ctx_decode = ctx.clone();
    let pipeline_handle = pipeline.clone();
    let ctx_persist = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(input) = msg else { break; };
                    let (trade, policy) = match input {
                        TradeInput::Raw(value) => {
                            let raw_trade = match serde_json::from_value::<SpotTrade>(value) {
                                Ok(raw_trade) => raw_trade,
                                Err(err) => {
                                    warn!("[SPOT] Invalid trade payload: {}", err);
                                    ctx_decode.metrics.record_ws_error("spot", "invalid_trade_parse");
                                    continue;
                                }
                            };
                            let trade = match Trade::try_from(raw_trade) {
                                Ok(trade) => trade,
                                Err(err) => {
                                    warn!("[SPOT] Invalid trade payload: {}", err);
                                    ctx_decode.metrics.record_ws_error("spot", "invalid_trade_parse");
                                    continue;
                                }
                            };
                            (trade, TradeIngestPolicy::live())
                        }
                        TradeInput::Prepared(trade, policy) => (trade, policy),
                    };

                    let envelope = TradeEnvelope { trade, policy };
                    if decoded_tx.send(envelope).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_validate = ctx.clone();
    let pipeline_handle = pipeline_handle.clone();
    let connection_manager = connection_manager.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = decoded_rx.recv() => {
                    let Some(envelope) = msg else { break; };
                    if !envelope.trade.is_valid() {
                        warn!("[SPOT] Invalid trade data received");
                        ctx_validate.metrics.record_ws_error("spot", "invalid_trade_data");
                        continue;
                    }

                    if envelope.policy.update_connection {
                        envelope.trade.log_details("SPOT");
                    }

                    if envelope.policy.update_connection {
                        let state = connection_manager.get_state().await;
                        if state.last_trade_timestamp > 0 {
                            let gap = envelope
                                .trade
                                .timestamp
                                .saturating_sub(state.last_trade_timestamp);
                            if gap > 10000 {
                                warn!("[SPOT] Gap detected: {} ms", gap);
                                let last_ts = state.last_trade_timestamp;
                                let current_ts = envelope.trade.timestamp;
                                let ctx_handle = ctx_validate.clone();
                                let pipeline_handle = pipeline_handle.clone();
                                spawn_detached(async move {
                                    if let Err(e) =
                                        detect_and_fill_gap(&ctx_handle, &pipeline_handle, last_ts, current_ts)
                                            .await
                                    {
                                        error!("Failed to fill gap: {}", e);
                                    }
                                });
                            }
                        }

                        connection_manager
                            .update_last_trade(envelope.trade.timestamp)
                            .await;
                    }

                    if validated_tx.send(envelope).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = validated_rx.recv() => {
                    let Some(envelope) = msg else { break; };
                    if ctx_persist.persist_raw_trades && envelope.policy.persist {
                        let stored_trade = StoredTrade::new(
                            (envelope.trade.price * 100.0) as u64,
                            (envelope.trade.quantity * 100000000.0) as u64,
                            envelope.trade.is_buyer_maker,
                            envelope.trade.timestamp,
                        );
                        {
                            let storage = ctx_persist.storage.lock().await;
                            if let Err(e) = storage.add_trade(stored_trade) {
                                error!("Failed to store trade: {}", e);
                            }
                        }
                    }

                    if persisted_tx.send(envelope).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_aggregate = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = persisted_rx.recv() => {
                    let Some(envelope) = msg else { break; };
                    let trade = envelope.trade;
                    let timer = PerfTimer::new("spot_trade_processing");

                    // Historical trades have already passed through persistence. They must not
                    // mutate live prices or cumulative analytics: doing so briefly pairs a stale
                    // spot price with the live perpetual price and creates a false premium spike.
                    if !envelope.policy.aggregate_trade_metrics {
                        ctx_aggregate.metrics.record_trade(
                            "spot_backfill",
                            timer.elapsed_micros() as f64,
                        );
                        continue;
                    }

                    {
                        let mut aggregate = ctx_aggregate.market_aggregator.lock().await;
                        let _ = aggregate.record_trade(NormalizedTrade {
                            venue: Venue::Binance,
                            market: MarketKind::Spot,
                            price: trade.price,
                            quantity_btc: trade.quantity,
                            is_buy: !trade.is_buyer_maker,
                            timestamp_ms: trade.timestamp,
                        });
                    }

                    let mut builder = ctx_aggregate.builder.lock().await;
                    let mut buffer = ctx_aggregate.buffer.lock().await;

                    if let Some(total_data) = builder.process_trade(
                        trade.price,
                        trade.quantity,
                        !trade.is_buyer_maker,
                        trade.timestamp,
                        TradeType::Spot,
                    ) {
                        buffer.push(total_data);
                    }

                    ctx_aggregate.metrics.record_trade("spot", timer.elapsed_micros() as f64);
                }
            }
        }
    });

    pipeline
}

fn spawn_open_interest_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<OpenInterestSample> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<OpenInterestSample>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<OpenInterestSample>(capacity);

    let ctx_validate = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(sample) = msg else { break; };
                    if sample.value <= 0.0 || sample.timestamp_ms == 0 {
                        ctx_validate.metrics.record_ws_error("futures", "invalid_open_interest");
                        continue;
                    }
                    if validated_tx.send(sample).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_apply = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = validated_rx.recv() => {
                    let Some(sample) = msg else { break; };
                    ctx_apply
                        .last_open_interest_ts
                        .store(sample.timestamp_ms, Ordering::Relaxed);
                    let mut aggregate = ctx_apply.market_aggregator.lock().await;
                    let _ = aggregate.update_open_interest(
                        Venue::Binance,
                        sample.value,
                        sample.timestamp_ms,
                    );
                    if let Some(price) = sample.price {
                        let _ = aggregate.update_perpetual_price(
                            Venue::Binance,
                            price,
                            sample.timestamp_ms,
                        );
                    }
                }
            }
        }
    });

    raw_tx
}

fn spawn_futures_trade_pipeline(
    ctx: Arc<BinanceContext>,
    connection_manager: Arc<ConnectionManager>,
) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<Trade>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<Trade>(capacity);
    let (persisted_tx, mut persisted_rx) = mpsc::channel::<Trade>(capacity);

    let ctx_decode = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(value) = msg else { break; };
                    let raw_trade = match serde_json::from_value::<PerpTrade>(value) {
                        Ok(raw_trade) => raw_trade,
                        Err(err) => {
                            warn!("[FUTURES] Invalid trade payload: {}", err);
                            ctx_decode.metrics.record_ws_error("futures", "invalid_trade_parse");
                            continue;
                        }
                    };
                    let trade = match Trade::try_from(raw_trade) {
                        Ok(trade) => trade,
                        Err(err) => {
                            warn!("[FUTURES] Invalid trade payload: {}", err);
                            ctx_decode.metrics.record_ws_error("futures", "invalid_trade_parse");
                            continue;
                        }
                    };
                    if decoded_tx.send(trade).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_validate = ctx.clone();
    let connection_manager = connection_manager.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = decoded_rx.recv() => {
                    let Some(trade) = msg else { break; };
                    if !trade.is_valid() {
                        ctx_validate.metrics.record_ws_error("futures", "invalid_trade_data");
                        continue;
                    }
                    connection_manager.update_last_trade(trade.timestamp).await;
                    if validated_tx.send(trade).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_persist = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = validated_rx.recv() => {
                    let Some(trade) = msg else { break; };
                    if ctx_persist.persist_raw_trades {
                        let stored_trade = StoredTrade::new(
                            (trade.price * 100.0) as u64,
                            (trade.quantity * 100_000_000.0) as u64,
                            trade.is_buyer_maker,
                            trade.timestamp,
                        );
                        {
                            let storage = ctx_persist.futures_storage.lock().await;
                            if let Err(error) = storage.add_trade(stored_trade) {
                                warn!(%error, "failed to persist BTCUSDT futures trade");
                            }
                        }
                    }

                    if persisted_tx.send(trade).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_aggregate = ctx.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = persisted_rx.recv() => {
                    let Some(trade) = msg else { break; };
                    let timer = PerfTimer::new("futures_trade_processing");
                    {
                        let mut aggregate = ctx_aggregate.market_aggregator.lock().await;
                        let _ = aggregate.record_trade(NormalizedTrade {
                            venue: Venue::Binance,
                            market: MarketKind::Perpetual,
                            price: trade.price,
                            quantity_btc: trade.quantity,
                            is_buy: !trade.is_buyer_maker,
                            timestamp_ms: trade.timestamp,
                        });
                    }
                    let mut builder = ctx_aggregate.builder.lock().await;
                    let mut buffer = ctx_aggregate.buffer.lock().await;

                    let _ = builder.process_aggregate_deviation_trade(
                        trade.price,
                        trade.quantity,
                        trade.timestamp,
                    );

                    if let Some(total_data) = builder.process_trade(
                        trade.price,
                        trade.quantity,
                        !trade.is_buyer_maker,
                        trade.timestamp,
                        TradeType::Perp,
                    ) {
                        buffer.push(total_data.clone());

                        broadcast_all_updates(&ctx_aggregate, &total_data).await;
                    } else {
                        if let Some(current_data) = builder.get_current_candle_data() {
                            broadcast_all_updates(&ctx_aggregate, &current_data).await;
                        }
                    }

                    ctx_aggregate.metrics.record_trade("futures", timer.elapsed_micros() as f64);
                }
            }
        }
    });

    raw_tx
}

#[derive(Serialize)]
struct HistoricalSnapshotPayload {
    schema_version: u16,
    r#type: String,
    data: Vec<TotalData>,
    count: usize,
}

async fn send_system_event(
    ctx: &BinanceContext,
    event: &str,
    status: &str,
    details: Option<String>,
    data: Option<Value>,
) {
    let message = WebSocketMessage::SystemEvent {
        event: event.to_string(),
        status: status.to_string(),
        details,
        data,
    };

    if let Ok(json) = message.to_json() {
        let _ = ctx.live_tx.send(json);
    }
}

async fn broadcast_historical_snapshot(ctx: &BinanceContext) -> Result<()> {
    let mut snapshot = {
        let buffer = ctx.buffer.lock().await;
        buffer.get_deduplicated_candles()
    };
    for item in &mut snapshot {
        item.candle_open_time = wire_time(item.candle_open_time);
        item.current_time = wire_time(item.current_time);
    }

    let count = snapshot.len();
    let payload = HistoricalSnapshotPayload {
        schema_version: WS_SCHEMA_VERSION,
        r#type: "historical".to_string(),
        data: snapshot,
        count,
    };

    let json = serde_json::to_string(&payload).map_err(|e| {
        TradingError::SystemError(format!("Failed to serialize historical payload: {}", e))
    })?;

    let _ = ctx.live_tx.send(json);

    Ok(())
}

/// Detect data gaps and trigger backfill if needed
async fn detect_and_fill_gap(
    ctx: &BinanceContext,
    trade_pipeline: &TradePipeline,
    last_timestamp: u64,
    current_timestamp: u64,
) -> Result<()> {
    if last_timestamp == 0 {
        return Ok(()); // No previous data to compare
    }

    let gap_ms = current_timestamp.saturating_sub(last_timestamp);

    // Ignore very small gaps (< 1 second)
    if gap_ms < 1000 {
        return Ok(());
    }

    // A recoverable gap is a normal startup/reconnection condition. Escalate only
    // when the configured historical window cannot recover it.
    if gap_ms > 3_600_000 {
        return Err(TradingError::DataGap(last_timestamp, current_timestamp));
    }
    if gap_ms > 60_000 {
        debug!("Recoverable data gap detected: {} ms", gap_ms);
        counter!("data_gaps_detected_total", "stream" => "spot").increment(1);
    }

    info!("Filling data gap of {} ms", gap_ms);

    // Use historical fetcher to fill the gap
    match ctx
        .spot_fetcher
        .fill_gap(&ctx.binance.symbol, last_timestamp, current_timestamp)
        .await
    {
        Ok(trades) => {
            info!("Fetched {} trades to fill gap", trades.len());
            let _ = process_historical_trades(
                ctx,
                trade_pipeline,
                trades,
                TradeIngestPolicy::backfill(),
            )
            .await;
            Ok(())
        }
        Err(e) => {
            ctx.metrics.record_ws_error("historical", "gap_fill_failed");
            Err(e)
        }
    }
}

/// Trigger reconciliation of the previous day's historical trades.
async fn trigger_previous_day_reconciliation(
    ctx: Arc<BinanceContext>,
    trade_pipeline: TradePipeline,
    symbol: &str,
) {
    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    let today = Utc::now().date_naive();
    let Some(previous_day) = today.pred_opt() else {
        return;
    };

    {
        let marker = ctx.last_daily_backfill.lock().await;
        if marker.as_ref() == Some(&previous_day) {
            return;
        }
    }

    {
        let mut in_progress = ctx.daily_backfill_in_progress.lock().await;
        if *in_progress {
            return;
        }
        *in_progress = true;
    }

    let storage = ctx.storage.clone();
    let fetcher = ctx.spot_fetcher.clone();
    let metrics = ctx.metrics.clone();
    let symbol = symbol.to_string();
    let ctx_handle = ctx.clone();
    let trade_pipeline = trade_pipeline.clone();

    spawn_detached(async move {
        if is_shutdown(&ctx_handle.shutdown_rx) {
            let mut in_progress = ctx_handle.daily_backfill_in_progress.lock().await;
            *in_progress = false;
            return;
        }

        let day_str = previous_day.format("%Y-%m-%d").to_string();
        send_system_event(
            &ctx_handle,
            "daily_backfill",
            "starting",
            Some(format!("Reconciling {}", day_str)),
            Some(json!({ "day": day_str })),
        )
        .await;

        let result = reconcile_previous_day(symbol, previous_day, storage, fetcher, metrics).await;
        match result {
            Ok(mut missing_trades) => {
                let added = missing_trades.len();

                if added > 0 {
                    missing_trades.sort_unstable_by_key(|trade| trade.timestamp);

                    let _ = process_historical_trades(
                        &ctx_handle,
                        &trade_pipeline,
                        missing_trades.clone(),
                        TradeIngestPolicy::backfill(),
                    )
                    .await;

                    if let Err(e) = broadcast_historical_snapshot(&ctx_handle).await {
                        error!("Failed to broadcast historical snapshot: {}", e);
                    }

                    send_system_event(
                        &ctx_handle,
                        "daily_backfill",
                        "completed",
                        Some(format!("Inserted {} trades for {}", added, day_str)),
                        Some(json!({ "day": day_str, "inserted": added })),
                    )
                    .await;
                } else {
                    send_system_event(
                        &ctx_handle,
                        "daily_backfill",
                        "completed",
                        Some(format!("No missing trades for {}", day_str)),
                        Some(json!({ "day": day_str, "inserted": 0 })),
                    )
                    .await;
                }

                let mut marker = ctx_handle.last_daily_backfill.lock().await;
                *marker = Some(previous_day);
            }
            Err(e) => {
                warn!(
                    "Previous-day trade reconciliation attempt for {} failed; the next schedule or spot reconnect will retry: {}",
                    previous_day, e
                );
                send_system_event(
                    &ctx_handle,
                    "daily_backfill",
                    "failed",
                    Some(e.to_string()),
                    Some(json!({ "day": day_str })),
                )
                .await;
            }
        }

        let mut in_progress = ctx_handle.daily_backfill_in_progress.lock().await;
        *in_progress = false;
    });
}

fn start_daily_reconciliation_task_if_needed(
    ctx: Arc<BinanceContext>,
    trade_pipeline: TradePipeline,
) {
    if !ctx.persist_raw_trades || !ctx.daily_reconciliation_settings.enabled {
        return;
    }

    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    if ctx
        .daily_reconciliation_task_started
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let ctx_handle = ctx.clone();
        let trade_pipeline = trade_pipeline.clone();
        spawn_detached(async move {
            run_daily_reconciliation_scheduler(ctx_handle, trade_pipeline).await;
        });
    }
}

async fn run_daily_reconciliation_scheduler(
    ctx: Arc<BinanceContext>,
    trade_pipeline: TradePipeline,
) {
    let settings = ctx.daily_reconciliation_settings.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    'scheduler: loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let now = Utc::now();
        let next_run = next_scheduled_run(now, &settings);

        let wait_duration = match next_run.signed_duration_since(now).to_std() {
            Ok(duration) => duration,
            Err(_) => Duration::from_secs(0),
        };

        if wait_duration.as_secs() > 0 {
            let sleep = tokio::time::sleep(wait_duration);
            tokio::pin!(sleep);
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || is_shutdown(&shutdown_rx) {
                        break 'scheduler;
                    }
                }
                _ = &mut sleep => {}
            }
        }

        if is_shutdown(&shutdown_rx) {
            break;
        }

        trigger_previous_day_reconciliation(
            ctx.clone(),
            trade_pipeline.clone(),
            &ctx.binance.symbol,
        )
        .await;
    }
}

fn next_scheduled_run(now: DateTime<Utc>, settings: &DailyReconciliationSettings) -> DateTime<Utc> {
    let grace = ChronoDuration::minutes(settings.grace_minutes as i64);
    let today = now.date_naive();

    let publish_naive = today.and_time(settings.publish_time_utc);
    let mut candidate = Utc.from_utc_datetime(&publish_naive) + grace;

    if candidate <= now {
        let next_day = today
            .checked_add_days(Days::new(1))
            .expect("failed to compute next day for schedule");
        let next_naive = next_day.and_time(settings.publish_time_utc);
        candidate = Utc.from_utc_datetime(&next_naive) + grace;
    }

    candidate
}

/// Fetch Binance's published data for the previous day and return missing trades.
async fn reconcile_previous_day(
    symbol: String,
    previous_day: NaiveDate,
    storage: Arc<Mutex<DataStorage>>,
    fetcher: Arc<HistoricalDataFetcher>,
    metrics: Arc<MetricsCollector>,
) -> Result<Vec<StoredTrade>> {
    let date_str = previous_day.format("%Y-%m-%d").to_string();
    let existing_trades = {
        let storage_guard = storage.lock().await;
        storage_guard.load_date_data(&date_str)?
    };

    let Some(start_dt) = previous_day.and_hms_opt(0, 0, 0) else {
        return Ok(Vec::new());
    };
    let start_time = start_dt
        .and_utc()
        .timestamp_millis()
        .try_into()
        .map_err(|_| TradingError::SystemError("Invalid start timestamp".to_string()))?;

    let next_day = previous_day
        .checked_add_days(Days::new(1))
        .ok_or_else(|| TradingError::SystemError("Failed to compute next day".to_string()))?;
    let Some(end_dt) = next_day.and_hms_opt(0, 0, 0) else {
        return Ok(Vec::new());
    };
    let end_time = end_dt
        .and_utc()
        .timestamp_millis()
        .checked_sub(1)
        .ok_or_else(|| TradingError::SystemError("Invalid end timestamp".to_string()))?
        .try_into()
        .map_err(|_| TradingError::SystemError("Invalid end timestamp".to_string()))?;

    let historical_trades = fetcher
        .fetch_historical_trades(&symbol, start_time, end_time)
        .await?;

    if historical_trades.is_empty() {
        return Ok(Vec::new());
    }

    let mut existing_index = HashSet::with_capacity(existing_trades.len().saturating_mul(2).max(1));
    for trade in &existing_trades {
        let _ = existing_index.insert((
            trade.timestamp,
            trade.price,
            trade.quantity,
            trade.is_buyer_maker,
        ));
    }

    let mut missing_trades = Vec::new();
    for trade in historical_trades {
        let key = (
            trade.timestamp,
            trade.price,
            trade.quantity,
            trade.is_buyer_maker,
        );
        if !existing_index.contains(&key) {
            missing_trades.push(trade);
        }
    }

    if missing_trades.is_empty() {
        return Ok(Vec::new());
    }

    metrics.record_trade("previous_day_backfill", missing_trades.len() as f64);
    Ok(missing_trades)
}

/// Process historical trades retrieved from the API and report the last timestamp applied.
async fn process_historical_trades(
    ctx: &BinanceContext,
    trade_pipeline: &TradePipeline,
    trades: Vec<StoredTrade>,
    policy: TradeIngestPolicy,
) -> Option<u64> {
    if trades.is_empty() {
        info!("No historical trades to process");
        return None;
    }

    info!("Processing {} historical trades", trades.len());

    let mut processed = 0usize;
    let mut skipped = 0usize;
    let mut last_timestamp = None;

    for trade in trades {
        if is_shutdown(&ctx.shutdown_rx) {
            break;
        }

        // Convert from stored integer format to floating point
        let price = trade.price as f64 / 100.0; // 2 decimal places for price
        let quantity = trade.quantity as f64 / 100000000.0; // 8 decimal places for quantity

        let trade_obj = Trade {
            price,
            quantity,
            is_buyer_maker: trade.is_buyer_maker,
            timestamp: trade.timestamp,
        };

        if !trade_obj.is_valid() {
            skipped += 1;
            continue;
        }

        last_timestamp = Some(trade_obj.timestamp);
        if trade_pipeline
            .send_prepared(trade_obj, policy)
            .await
            .is_err()
        {
            report_pipeline_closed(ctx, "historical_trade");
            break;
        }

        processed += 1;
    }

    info!(
        "Processed {} historical trades ({} skipped)",
        processed, skipped
    );

    ctx.metrics.record_trade("historical", processed as f64);
    last_timestamp
}

/// Broadcasts complete updates for all indicators when data changes
async fn broadcast_all_updates(ctx: &BinanceContext, total_data: &TotalData) {
    use crate::websocket::outbound::WebSocketMessage;
    let time = wire_time(total_data.candle_open_time);
    // Send candle update
    let candle_msg = WebSocketMessage::CandleUpdate {
        time,
        open: total_data.candle.open,
        high: total_data.candle.high,
        low: total_data.candle.low,
        close: total_data.candle.close,
        volume: total_data.candle.volume,
    };

    if let Ok(json) = candle_msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }

    let cvd_msg = WebSocketMessage::CvdUpdate {
        time,
        perp_cvd: total_data.cumulative_perp_volume_delta,
        spot_cvd: total_data.cumulative_spot_volume_delta,
    };

    if let Ok(json) = cvd_msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }

    // Send bands update
    if total_data.bands.vwap != 0.0 {
        let bands_msg = WebSocketMessage::BandsUpdate {
            time,
            vwap: total_data.bands.vwap,
            std: total_data.bands.std,
            outer_upper: total_data.bands.outer_upper,
            outer_lower: total_data.bands.outer_lower,
            inner_upper: total_data.bands.inner_upper,
            inner_lower: total_data.bands.inner_lower,
        };

        if let Ok(json) = bands_msg.to_json() {
            let _ = ctx.live_tx.send(json);
        }
    }
}

/// Fetch the latest Binance perpetual open-interest observation.
async fn fetch_current_open_interest(ctx: &BinanceContext) -> Result<f64> {
    #[derive(Deserialize)]
    struct OpenInterestResponse {
        #[serde(rename = "openInterest")]
        open_interest: String,
    }

    let url = format!(
        "{}/fapi/v1/openInterest?symbol={}",
        ctx.binance.api_base_url.trim_end_matches('/'),
        ctx.binance.symbol
    );
    let endpoint = "/fapi/v1/openInterest";

    // Check rate limit first
    ctx.rate_limiter.acquire(endpoint).await?;

    // Use circuit breaker for API calls
    ctx.api_breaker
        .call(|| async {
            let timer = PerfTimer::new("binance_api_open_interest");
            let start = Instant::now();

            let response = ctx
                .futures_fetcher
                .http_client()
                .get(&url)
                .send()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let status = response.status().as_u16();
            let duration_ms = start.elapsed().as_millis() as f64;

            // Record metrics
            ctx.metrics
                .record_api_request(endpoint, "GET", duration_ms, status);

            // Check for rate limiting response
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance API rate limit exceeded (1200/60s)".to_string(),
                ));
            }

            if !response.status().is_success() {
                return Err(TradingError::ApiError(format!(
                    "Failed to connect to Binance API: {}",
                    response.status()
                )));
            }

            let data: OpenInterestResponse = response
                .json()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let oi = data.open_interest.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid open interest value".to_string())
            })?;

            timer.record_histogram("api_request_duration");
            Ok(oi)
        })
        .await
}

async fn fetch_open_interest_history(
    ctx: &BinanceContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<OpenInterestSample>> {
    #[derive(Deserialize)]
    struct OpenInterestHistResponse {
        #[serde(rename = "sumOpenInterest")]
        sum_open_interest: String,
        #[serde(rename = "sumOpenInterestValue")]
        sum_open_interest_value: Option<String>,
        #[serde(rename = "timestamp")]
        timestamp: u64,
    }

    let endpoint = "/futures/data/openInterestHist";
    let mut current_start = start_time;
    let mut samples = Vec::new();

    while current_start <= end_time {
        // Binance returns the most recent records when a requested range exceeds the limit.
        // Bound each page so pagination proceeds from the requested session start.
        let page_end = open_interest_page_end(current_start, end_time);
        let url = format!(
            "{}{}?symbol={}&period=5m&startTime={}&endTime={}&limit=500",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            endpoint,
            ctx.binance.symbol,
            current_start,
            page_end
        );

        ctx.rate_limiter.acquire(endpoint).await?;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let timer = PerfTimer::new("binance_api_open_interest_hist");
                let start = Instant::now();
                let response = ctx
                    .futures_fetcher
                    .http_client()
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

                let status = response.status().as_u16();
                let duration_ms = start.elapsed().as_millis() as f64;
                ctx.metrics
                    .record_api_request(endpoint, "GET", duration_ms, status);

                if status == 429 {
                    return Err(TradingError::RateLimitExceeded(
                        "Binance API rate limit exceeded".to_string(),
                    ));
                }
                if !response.status().is_success() {
                    return Err(TradingError::ApiError(format!(
                        "Failed to fetch open interest history: {}",
                        response.status()
                    )));
                }

                let payload: Vec<OpenInterestHistResponse> = response
                    .json()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

                let mut batch_samples = Vec::with_capacity(payload.len());
                for item in payload {
                    let value = item.sum_open_interest.parse::<f64>().map_err(|_| {
                        TradingError::InvalidTradeData("Invalid open interest value".to_string())
                    })?;
                    let price = item
                        .sum_open_interest_value
                        .as_deref()
                        .and_then(|notional| notional.parse::<f64>().ok())
                        .filter(|notional| notional.is_finite() && *notional > 0.0)
                        .map(|notional| notional / value);
                    batch_samples.push(OpenInterestSample {
                        value,
                        price: price.filter(|_| value > 0.0),
                        timestamp_ms: item.timestamp,
                    });
                }

                timer.record_histogram("api_request_duration");
                Ok(batch_samples)
            })
            .await?;

        if batch.is_empty() {
            break;
        }

        let last_ts = batch
            .last()
            .map(|sample| sample.timestamp_ms)
            .unwrap_or(current_start);
        samples.extend(batch);

        if last_ts >= end_time || last_ts <= current_start {
            break;
        }
        current_start = last_ts.saturating_add(1);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    samples.sort_unstable_by_key(|sample| sample.timestamp_ms);
    samples.dedup_by_key(|sample| sample.timestamp_ms);
    Ok(samples)
}

async fn fetch_futures_price_klines(
    ctx: &BinanceContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<HistoricalMinute>> {
    const ENDPOINT: &str = "/fapi/v1/klines";
    const MINUTE_MS: u64 = 60_000;
    let mut current_start = start_time;
    let mut candles = Vec::new();

    while current_start <= end_time {
        let url = format!(
            "{}{}?symbol={}&interval=1m&startTime={}&endTime={}&limit=1000",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            ENDPOINT,
            ctx.binance.symbol,
            current_start,
            end_time
        );
        ctx.rate_limiter.acquire(ENDPOINT).await?;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let started = Instant::now();
                let response = ctx
                    .futures_fetcher
                    .http_client()
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;
                let status = response.status().as_u16();
                ctx.metrics.record_api_request(
                    ENDPOINT,
                    "GET",
                    started.elapsed().as_millis() as f64,
                    status,
                );
                if status == 429 {
                    return Err(TradingError::RateLimitExceeded(
                        "Binance API rate limit exceeded".to_string(),
                    ));
                }
                if !response.status().is_success() {
                    return Err(TradingError::ApiError(format!(
                        "Failed to fetch futures klines: {}",
                        response.status()
                    )));
                }
                response
                    .json::<Vec<Vec<Value>>>()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))
            })
            .await?;

        if batch.is_empty() {
            break;
        }

        let mut last_open_time = current_start;
        for row in batch {
            let Some(open_time_ms) = row.first().and_then(parse_value_u64) else {
                continue;
            };
            last_open_time = last_open_time.max(open_time_ms);
            if open_time_ms > end_time {
                continue;
            }
            let values = (
                row.get(1).and_then(parse_value_f64),
                row.get(2).and_then(parse_value_f64),
                row.get(3).and_then(parse_value_f64),
                row.get(4).and_then(parse_value_f64),
                row.get(7).and_then(parse_value_f64),
            );
            let (Some(open), Some(high), Some(low), Some(close), Some(quote_volume)) = values
            else {
                continue;
            };
            if open <= 0.0
                || high < open.max(close)
                || low > open.min(close)
                || low <= 0.0
                || quote_volume < 0.0
            {
                continue;
            }
            candles.push(HistoricalMinute {
                open_time_ms,
                candle: crate::math::types::Candle {
                    open,
                    high,
                    low,
                    close,
                    volume: quote_volume,
                },
            });
        }

        if last_open_time >= end_time || last_open_time < current_start {
            break;
        }
        current_start = last_open_time.saturating_add(MINUTE_MS);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    candles.sort_unstable_by_key(|minute| minute.open_time_ms);
    candles.dedup_by_key(|minute| minute.open_time_ms);
    Ok(candles)
}

async fn bootstrap_market_history(ctx: &BinanceContext) -> Result<usize> {
    const MINUTE_MS: u64 = 60_000;
    let now = current_unix_time();
    let end_time = (now / MINUTE_MS)
        .saturating_mul(MINUTE_MS)
        .saturating_sub(1);
    let chart_start_time = {
        let builder = ctx.builder.lock().await;
        builder.session_start_for(end_time)
    };
    let futures = fetch_futures_price_klines(ctx, chart_start_time, end_time).await?;
    if futures.is_empty() {
        return Err(TradingError::ApiError(
            "Binance returned no closed futures klines for chart bootstrap".to_string(),
        ));
    }

    let remote_rows = {
        let mut builder = ctx.builder.lock().await;
        builder.history_snapshot_since(&futures, chart_start_time)
    };
    let data_dir = {
        let storage = ctx.storage.lock().await;
        storage.data_dir()
    };
    let path = crate::history_state::minute_rows_path(&data_dir, chart_start_time);
    let mut persisted =
        crate::history_state::load(&path, chart_start_time).unwrap_or_else(|error| {
            warn!(%error, path = %path.display(), "persisted minute history unavailable");
            Vec::new()
        });
    let in_memory_live = {
        let buffer = ctx.buffer.lock().await;
        buffer
            .get_all_data()
            .into_iter()
            .filter(|row| row.provenance.candle == MetricSource::LiveStream)
            .collect::<Vec<_>>()
    };
    persisted.extend(in_memory_live);
    let rows = crate::history_state::merge(remote_rows, persisted);
    let count = rows.len();
    {
        let mut builder = ctx.builder.lock().await;
        builder.seed_enriched_history(&rows);
    }
    {
        let mut buffer = ctx.buffer.lock().await;
        buffer.replace_all(rows);
    }
    Ok(count)
}
async fn backfill_open_interest_range(
    ctx: Arc<BinanceContext>,
    open_interest_tx: mpsc::Sender<OpenInterestSample>,
    start_time: u64,
    end_time: u64,
) {
    match fetch_open_interest_history(&ctx, start_time, end_time).await {
        Ok(samples) => {
            if samples.is_empty() {
                return;
            }
            for sample in samples {
                match open_interest_tx.try_send(sample) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "open_interest_backfill").increment(1);
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        report_pipeline_closed(&ctx, "futures_open_interest_backfill");
                        break;
                    }
                }
            }
        }
        Err(e) => warn!("[FUTURES] Failed to backfill open interest: {}", e),
    }
}

fn spawn_open_interest_backfill_monitor(
    ctx: Arc<BinanceContext>,
    open_interest_tx: mpsc::Sender<OpenInterestSample>,
) {
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(BACKFILL_CHECK_INTERVAL_SECS));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                _ = interval.tick() => {}
            }

            if is_shutdown(&shutdown_rx) {
                break;
            }

            let now = current_unix_time();
            let last_update = ctx.last_open_interest_ts.load(Ordering::Relaxed);
            if last_update != 0 && now.saturating_sub(last_update) < OPEN_INTEREST_STALE_MS {
                continue;
            }

            if !should_attempt_backfill(
                &ctx.last_open_interest_backfill_ts,
                now,
                OPEN_INTEREST_BACKFILL_COOLDOWN_MS,
            ) {
                continue;
            }

            let (start_time, end_time) =
                clamp_backfill_window(last_update, now, OPEN_INTEREST_LOOKBACK_MS);
            if start_time >= end_time {
                continue;
            }

            backfill_open_interest_range(
                ctx.clone(),
                open_interest_tx.clone(),
                start_time,
                end_time,
            )
            .await;
        }
    });
}

/// Enhanced main entry point with robust reconnection and data continuity
pub async fn start_binance_stream(ctx: Arc<BinanceContext>) {
    info!("Starting Binance streams with data integrity checks");
    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    // Prepare spot connection manager and pipelines before startup replay/backfill
    let config = reconnection_config(&ctx.binance);

    let spot_fetcher = ctx.spot_fetcher.clone();
    let spot_connection_manager = Arc::new(ConnectionManager::with_config(
        ctx.binance.spot_stream_url(),
        "SPOT",
        ctx.binance.symbol.clone(),
        spot_fetcher,
        config,
    ));
    let spot_trade_pipeline =
        spawn_spot_trade_pipeline(ctx.clone(), spot_connection_manager.clone());
    start_daily_reconciliation_task_if_needed(ctx.clone(), spot_trade_pipeline.clone());

    match bootstrap_market_history(&ctx).await {
        Ok(count) => {
            info!(
                "Loaded {} provenance-aware market rows for the current weekly session",
                count
            );
            if let Err(err) = broadcast_historical_snapshot(&ctx).await {
                warn!("Failed to publish bootstrapped price history: {}", err);
            }
        }
        Err(err) => warn!("Unable to bootstrap market history: {}", err),
    }

    // Step 1: Check stored data integrity and find gaps
    let mut last_stored_timestamp = 0u64;
    {
        let storage = ctx.storage.lock().await;

        // Load recent data to check for gaps
        let trades = storage.load_today_data().unwrap_or_else(|_| Vec::new());

        if !trades.is_empty() {
            // Find the last timestamp
            if let Some(last_trade) = trades.last() {
                last_stored_timestamp = last_trade.timestamp;
                info!("Last stored trade timestamp: {}", last_stored_timestamp);
            }

            let gap_summary = summarize_stored_trade_gaps(&trades);
            if gap_summary.count > 0 {
                info!(
                    gap_count = gap_summary.count,
                    largest_gap_ms = gap_summary.largest_gap_ms,
                    "Archived spot-trade continuity audit complete; gaps do not affect the provenance-aware historical indicators"
                );
            }

            info!(
                "Found {} stored spot trades; retaining them for storage continuity without replaying asymmetric analytics",
                trades.len()
            );
        } else {
            info!("No stored data found; starting fresh");
        }
    }

    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    // Step 2: Check for gap between stored data and current time
    if last_stored_timestamp > 0 {
        let current_time = current_unix_time();
        let gap_ms = current_time.saturating_sub(last_stored_timestamp);

        if gap_ms > 60000 {
            info!(
                gap_ms,
                "Stored spot-trade tail is behind real time; recovering it before live ingest"
            );

            // Backfill the gap
            info!(
                "Backfilling gap from {} to {}",
                last_stored_timestamp, current_time
            );

            match detect_and_fill_gap(
                &ctx,
                &spot_trade_pipeline,
                last_stored_timestamp,
                current_time,
            )
            .await
            {
                Ok(()) => info!("Gap successfully filled"),
                Err(e) => error!("Failed to fill gap: {}", e),
            }
        }
    }

    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    // Start enhanced streams with connection management
    let spot = start_enhanced_spot_stream(
        ctx.clone(),
        spot_connection_manager.clone(),
        spot_trade_pipeline.clone(),
    );
    let futures = start_enhanced_futures_stream(ctx);
    tokio::join!(spot, futures);
}

/// Enhanced spot stream with connection management
async fn start_enhanced_spot_stream(
    ctx: Arc<BinanceContext>,
    connection_manager: Arc<ConnectionManager>,
    trade_pipeline: TradePipeline,
) {
    let trade_pipeline = trade_pipeline.clone();
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut shutdown_rx = ctx.shutdown_rx.clone();

    loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let (ws_stream, reused_stream) = match pending_stream.take() {
            Some(stream) => (stream, true),
            None => match connection_manager.connect().await {
                Ok(stream) => (stream, false),
                Err(e) => {
                    error!("[SPOT] Failed to connect: {}", e);
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                if let Some(last_ts) = process_historical_trades(
                                    &ctx,
                                    &trade_pipeline,
                                    outcome.gap_trades,
                                    TradeIngestPolicy::backfill(),
                                )
                                .await
                                {
                                    connection_manager.update_last_trade(last_ts).await;
                                }
                            }
                            pending_stream = Some(outcome.stream);
                            info!("[SPOT] Reconnection successful");
                            trigger_previous_day_reconciliation(
                                ctx.clone(),
                                trade_pipeline.clone(),
                                &ctx.binance.symbol,
                            )
                            .await;
                        }
                        Err(err) => {
                            error!("[SPOT] Reconnection failed: {}", err);
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        info!("[SPOT] Connected to Binance trade stream");
        ctx.metrics.set_connection_count(1.0);

        if !reused_stream {
            // Check for gap and fill if needed
            let state = connection_manager.get_state().await;
            if state.last_trade_timestamp > 0 {
                let current_time = current_unix_time();
                let gap = current_time.saturating_sub(state.last_trade_timestamp);

                if gap >= 1000 {
                    info!(
                        "[SPOT] Detected gap of {} ms, filling with historical data",
                        gap
                    );
                    match connection_manager
                        .fill_gap(state.last_trade_timestamp, current_time)
                        .await
                    {
                        Ok(trades) => {
                            if let Some(last_ts) = process_historical_trades(
                                &ctx,
                                &trade_pipeline,
                                trades,
                                TradeIngestPolicy::backfill(),
                            )
                            .await
                            {
                                connection_manager.update_last_trade(last_ts).await;
                            }
                        }
                        Err(e) => {
                            error!("[SPOT] Failed to fill gap: {}", e);
                        }
                    }
                }
            }

            trigger_previous_day_reconciliation(
                ctx.clone(),
                trade_pipeline.clone(),
                &ctx.binance.symbol,
            )
            .await;
        }

        // Set up health monitoring
        let ping_interval_secs = connection_manager.ping_interval_secs().max(1);
        let health_check_interval = tokio::time::interval(Duration::from_secs(ping_interval_secs));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                // Handle incoming messages
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            // Record WebSocket message metric
                            ctx.metrics.record_ws_message("spot");

                            // Parse the stream message to determine event type
                            if let Ok(stream_msg) = serde_json::from_str::<StreamMessage>(&text) {
                                if stream_msg.stream.contains("@trade") {
                                    match trade_pipeline.try_send_raw(stream_msg.data) {
                                        Ok(()) => {}
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "ingest").increment(1);
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => {
                                            report_pipeline_closed(&ctx, "spot_trade");
                                            break;
                                        }
                                    }
                                }
                            } else {
                                ctx.metrics.record_ws_error("spot", "invalid_stream_format");
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            ctx.metrics.record_ws_message("spot_ping");
                            if let Err(e) = write.send(Message::Pong(payload)).await {
                                error!("Error sending SPOT pong: {}", e);
                                ctx.metrics.record_ws_error("spot", "pong_failed");
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {
                            ctx.metrics.record_ws_message("spot_pong");
                            ctx.last_spot_pong_ts
                                .store(current_unix_time(), Ordering::Relaxed);
                        }
                        Some(Ok(Message::Close(frame))) => {
                            warn!("SPOT stream closed: {:?}", frame);
                            ctx.metrics.record_ws_error("spot", "connection_closed");
                            break;
                        }
                        Some(Err(e)) => {
                            error!("WebSocket error on SPOT stream: {}", e);
                            ctx.metrics.record_ws_error("spot", &e.to_string());
                            break;
                        }
                        None => {
                            warn!("SPOT stream ended");
                            ctx.metrics.record_ws_error("spot", "stream_ended");
                            break;
                        }
                        _ => {}
                    }
                }

                // Periodic health check
                _ = health_check_interval.tick() => {
                    debug!("[SPOT] Performing health check");
                    let now = current_unix_time();
                    let last_ping = ctx.last_spot_ping_ts.load(Ordering::Relaxed);
                    let last_pong = ctx.last_spot_pong_ts.load(Ordering::Relaxed);
                    let pong_timeout_ms = connection_manager
                        .pong_timeout_secs()
                        .saturating_mul(1000);
                    if pong_timeout_ms > 0
                        && last_ping > 0
                        && last_pong < last_ping
                        && now.saturating_sub(last_ping) > pong_timeout_ms
                    {
                        ctx.metrics.record_ws_error("spot", "pong_timeout");
                        break;
                    }
                    if !connection_manager.monitor_health(&mut write).await {
                        ctx.metrics.record_ws_error("spot", "health_ping_failed");
                        break;
                    }
                    ctx.last_spot_ping_ts.store(now, Ordering::Relaxed);
                    // The connection is implicitly healthy if we're still receiving messages
                    let state = connection_manager.get_state().await;
                    debug!("[SPOT] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        ctx.metrics.set_connection_count(0.0);

        if is_shutdown(&shutdown_rx) {
            info!("[SPOT] Stream stopped");
            break;
        }
        warn!("[SPOT] Disconnected from Binance stream");

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    if let Some(last_ts) = process_historical_trades(
                        &ctx,
                        &trade_pipeline,
                        outcome.gap_trades,
                        TradeIngestPolicy::backfill(),
                    )
                    .await
                    {
                        connection_manager.update_last_trade(last_ts).await;
                    }
                }
                pending_stream = Some(outcome.stream);
                info!("[SPOT] Reconnection successful");
                trigger_previous_day_reconciliation(
                    ctx.clone(),
                    trade_pipeline.clone(),
                    &ctx.binance.symbol,
                )
                .await;
            }
            Err(e) => {
                error!("[SPOT] Reconnection failed: {}", e);
                pending_stream = None;
            }
        }
    }
}

/// Enhanced futures stream with connection management
async fn start_enhanced_futures_stream(ctx: Arc<BinanceContext>) {
    // Subscribe to the Binance perpetual trade stream used for price candles.
    let url = ctx.binance.futures_stream_url();

    // Create custom reconnection config for futures
    let config = reconnection_config(&ctx.binance);

    let futures_fetcher = ctx.futures_fetcher.clone();
    let connection_manager = Arc::new(ConnectionManager::with_config(
        url,
        "FUTURES",
        ctx.binance.symbol.clone(),
        futures_fetcher,
        config,
    ));
    let trade_tx = spawn_futures_trade_pipeline(ctx.clone(), connection_manager.clone());
    let open_interest_tx = spawn_open_interest_pipeline(ctx.clone());
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut shutdown_rx = ctx.shutdown_rx.clone();

    if !is_shutdown(&shutdown_rx) {
        match fetch_current_open_interest(&ctx).await {
            Ok(oi) => {
                if is_shutdown(&shutdown_rx) {
                    return;
                }
                info!("Initial open interest: {} BTC", oi);
                let observed_at = current_unix_time();
                ctx.last_open_interest_ts
                    .store(observed_at, Ordering::Relaxed);
                let sample = OpenInterestSample {
                    value: oi,
                    price: None,
                    timestamp_ms: observed_at,
                };
                if open_interest_tx.send(sample).await.is_err() {
                    report_pipeline_closed(&ctx, "futures_open_interest_initialization");
                }
            }
            Err(e) => {
                warn!("Failed to fetch initial open interest: {}", e);

                if matches!(e, TradingError::RateLimitExceeded(_)) {
                    warn!("Rate limited on startup, waiting 60 seconds");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            }
        }
    }

    // Start stale-data recovery only after the initial observation has had a
    // chance to establish freshness. Starting it earlier races the seed and can
    // launch a redundant two-hour history request during every startup.
    spawn_open_interest_backfill_monitor(ctx.clone(), open_interest_tx.clone());

    // Spawn background task for open interest updates
    {
        let ctx_handle = ctx.clone();
        let mut shutdown_rx = ctx.shutdown_rx.clone();
        let open_interest_tx = open_interest_tx.clone();
        spawn_detached(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // Tokio intervals tick immediately once. Consume that tick so the
            // seed request is not duplicated as soon as it completes.
            interval.tick().await;
            let mut consecutive_failures = 0u32;
            let mut last_success = Instant::now();
            loop {
                tokio::select! {
                    result = shutdown_rx.changed() => {
                        if result.is_err() || is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    _ = interval.tick() => {}
                }

                if is_shutdown(&shutdown_rx) {
                    break;
                }

                match fetch_current_open_interest(&ctx_handle).await {
                    Ok(oi) => {
                        if consecutive_failures > 0 {
                            info!(
                                failed_attempts = consecutive_failures,
                                "open-interest polling recovered"
                            );
                        }
                        consecutive_failures = 0;
                        last_success = Instant::now();
                        let observed_at = current_unix_time();
                        ctx_handle
                            .last_open_interest_ts
                            .store(observed_at, Ordering::Relaxed);
                        let prev_oi = {
                            let builder = ctx_handle.builder.lock().await;
                            builder.get_latest_open_interest()
                        };

                        if (oi - prev_oi).abs() > 0.001 {
                            let sample = OpenInterestSample {
                                value: oi,
                                price: None,
                                timestamp_ms: observed_at,
                            };
                            match open_interest_tx.try_send(sample) {
                                Ok(()) => {}
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "open_interest").increment(1);
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    report_pipeline_closed(
                                        &ctx_handle,
                                        "futures_open_interest_poll",
                                    );
                                    break;
                                }
                            }

                            debug!(
                                "[OI API] {} → {} BTC ({:+.3}%)",
                                prev_oi,
                                oi,
                                if prev_oi != 0.0 {
                                    (oi - prev_oi) / prev_oi * 100.0
                                } else {
                                    0.0
                                }
                            );
                        }
                    }
                    Err(e) => {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        let stale_for = last_success.elapsed();
                        if stale_for >= Duration::from_millis(OPEN_INTEREST_STALE_MS) {
                            warn!(
                                failed_attempts = consecutive_failures,
                                stale_for_ms = stale_for.as_millis() as u64,
                                error = %e,
                                "open-interest polling remains unavailable; retaining the last valid observation"
                            );
                        } else {
                            debug!(
                                failed_attempts = consecutive_failures,
                                error = %e,
                                "transient open-interest poll failure; the next scheduled poll will retry"
                            );
                        }
                    }
                }
            }
        });
    }

    loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let ws_stream = match pending_stream.take() {
            Some(stream) => stream,
            None => match connection_manager.connect().await {
                Ok(stream) => stream,
                Err(e) => {
                    error!("[FUTURES] Failed to connect: {}", e);
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                debug!(
                                    "[FUTURES] Gap trades ({}) ignored for futures stream",
                                    outcome.gap_trades.len()
                                );
                            }
                            pending_stream = Some(outcome.stream);
                            info!("[FUTURES] Reconnection successful");
                        }
                        Err(err) => {
                            error!("[FUTURES] Reconnection failed: {}", err);
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        info!("[FUTURES] Connected to Binance stream");
        ctx.metrics.set_connection_count(2.0); // Both spot and futures connected
        let ping_interval_secs = connection_manager.ping_interval_secs().max(1);
        let health_check_interval = tokio::time::interval(Duration::from_secs(ping_interval_secs));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                        result = shutdown_rx.changed() => {
                            if result.is_err() || is_shutdown(&shutdown_rx) {
                                break;
                            }
                        }
                        msg = read.next() => {
                            match msg {
                                Some(Ok(Message::Text(text))) => {
                                    ctx.metrics.record_ws_message("futures");

                                    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                        let stream_type = parsed["stream"].as_str().unwrap_or("");
                                        let data_field = &parsed["data"];

                                        if stream_type.ends_with("@trade") {
                                            if is_non_positive_trade_payload(data_field) {
                                                counter!(
                                                    "market_events_ignored_total",
                                                    "stream" => "futures",
                                                    "reason" => "non_positive_trade"
                                                )
                                                .increment(1);
                                                debug!(
                                                    event_type = data_field["e"].as_str().unwrap_or("unknown"),
                                                    symbol = data_field["s"].as_str().unwrap_or("unknown"),
                                                    "ignored non-positive futures trade event"
                                                );
                                                continue;
                                            }
                                            match trade_tx.try_send(data_field.clone()) {
                                                Ok(()) => {}
                                                Err(mpsc::error::TrySendError::Full(_)) => {
                                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "ingest").increment(1);
                                                }
                                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                                    report_pipeline_closed(&ctx, "futures_trade");
                                                    break;
                                                }
                                            }
                                        }
                                    } else {
                                        ctx.metrics.record_ws_error("futures", "invalid_json");
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    ctx.metrics.record_ws_message("futures_ping");
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        error!("Error sending FUTURES pong: {}", e);
                                        ctx.metrics.record_ws_error("futures", "pong_failed");
                                        break;
                                    }
                                }
                                Some(Ok(Message::Pong(_))) => {
                                    ctx.metrics.record_ws_message("futures_pong");
                                    ctx.last_futures_pong_ts
                                        .store(current_unix_time(), Ordering::Relaxed);
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    warn!("FUTURES stream closed: {:?}", frame);
                                    ctx.metrics.record_ws_error("futures", "connection_closed");
                                    break;
                                }
                                Some(Err(e)) => {
                                    error!("WebSocket error on FUTURES stream: {}", e);
                                    ctx.metrics.record_ws_error("futures", &e.to_string());
                                    break;
                                }
                                None => {
                                    warn!("FUTURES stream ended");
                                    ctx.metrics.record_ws_error("futures", "stream_ended");
                                    break;
                                }
                                _ => {}
                            }
                        }

                _ = health_check_interval.tick() => {
                    debug!("[FUTURES] Performing health check");
                    let now = current_unix_time();
                    let last_ping = ctx.last_futures_ping_ts.load(Ordering::Relaxed);
                    let last_pong = ctx.last_futures_pong_ts.load(Ordering::Relaxed);
                    let pong_timeout_ms = connection_manager
                        .pong_timeout_secs()
                        .saturating_mul(1000);
                    if pong_timeout_ms > 0
                        && last_ping > 0
                        && last_pong < last_ping
                        && now.saturating_sub(last_ping) > pong_timeout_ms
                    {
                        ctx.metrics.record_ws_error("futures", "pong_timeout");
                        break;
                    }
                    if !connection_manager.monitor_health(&mut write).await {
                        ctx.metrics.record_ws_error("futures", "health_ping_failed");
                        break;
                    }
                    ctx.last_futures_ping_ts
                        .store(now, Ordering::Relaxed);
                    let state = connection_manager.get_state().await;
                    debug!("[FUTURES] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        ctx.metrics.set_connection_count(1.0); // Only spot connected

        if is_shutdown(&shutdown_rx) {
            info!("[FUTURES] Stream stopped");
            break;
        }
        warn!("[FUTURES] Disconnected from Binance stream");

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    debug!(
                        "[FUTURES] Gap trades ({}) ignored for futures stream",
                        outcome.gap_trades.len()
                    );
                }
                pending_stream = Some(outcome.stream);
                info!("[FUTURES] Reconnection successful");
            }
            Err(e) => {
                error!("[FUTURES] Reconnection failed: {}", e);
                pending_stream = None;
                // Continue loop to retry
            }
        }
    }
}
