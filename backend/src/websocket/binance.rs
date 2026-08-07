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
use super::outbound::{WebSocketMessage, WS_SCHEMA_VERSION};

// === MATH MODULES ===
use crate::math::order_book::{
    ApplyOutcome, DepthLevel, DepthSnapshot, DepthUpdate, LocalOrderBook,
};
use crate::math::rolling_week::RollingWeeklyData;
use crate::math::trades::{EnhancedCandlestickBuilder, TradeType};
use crate::math::types::{
    HistoricalMinute, HistoricalOpenInterest, HistoricalPremium, MetricSource, TotalData,
};
use crate::math::volume_profile::VolumeProfile;
use crate::storage::{
    BookTickerMarket, BookTickerSnapshot, BookTickerStorage, DataStorage, StoredTrade,
};

// === Professional Features ===
use crate::circuit_breaker::CircuitBreaker;
use crate::config::{BinanceConfig, DataManagementConfig};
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
    #[serde(rename = "f")]
    first_trade_id: Option<u64>,
    #[serde(rename = "l")]
    last_trade_id: Option<u64>,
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
    #[serde(rename = "f")]
    first_trade_id: Option<u64>,
    #[serde(rename = "l")]
    last_trade_id: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct BookTicker {
    #[serde(rename = "b")]
    bid_price: String,
    #[serde(rename = "B")]
    bid_quantity: String,
    #[serde(rename = "a")]
    ask_price: String,
    #[serde(rename = "A")]
    ask_quantity: String,
    #[serde(rename = "E")]
    event_time: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct BookTickerUpdate {
    bid: f64,
    ask: f64,
    bid_qty: f64,
    ask_qty: f64,
    timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy)]
struct MarkPriceUpdate {
    price: f64,
    index_price: Option<f64>,
    timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct OpenInterestSample {
    value: f64,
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
struct ForceOrderEvent {
    #[serde(rename = "E")]
    event_time_ms: Option<u64>,
    #[serde(rename = "o")]
    order: ForceOrderPayload,
}

#[derive(Debug, Deserialize)]
struct ForceOrderPayload {
    #[serde(rename = "S")]
    side: String,
    #[serde(rename = "z")]
    filled_qty: Option<String>,
    #[serde(rename = "q")]
    quantity: String,
    #[serde(rename = "ap")]
    average_price: Option<String>,
    #[serde(rename = "p")]
    price: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawDepthSnapshot {
    #[serde(rename = "lastUpdateId")]
    last_update_id: u64,
    bids: Vec<[String; 2]>,
    asks: Vec<[String; 2]>,
}

#[derive(Debug, Deserialize)]
struct RawDepthUpdate {
    #[serde(rename = "E")]
    event_time_ms: u64,
    #[serde(rename = "U")]
    first_update_id: u64,
    #[serde(rename = "u")]
    final_update_id: u64,
    #[serde(rename = "b")]
    bids: Vec<[String; 2]>,
    #[serde(rename = "a")]
    asks: Vec<[String; 2]>,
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
    exchange_trade_count: u64,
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
    broadcast_live_updates: bool,
    aggregate_trade_metrics: bool,
    update_spot_pressure: bool,
}

impl TradeIngestPolicy {
    const fn live() -> Self {
        Self {
            update_connection: true,
            persist: true,
            broadcast_live_updates: true,
            aggregate_trade_metrics: true,
            update_spot_pressure: true,
        }
    }

    const fn backfill() -> Self {
        Self {
            update_connection: false,
            persist: true,
            broadcast_live_updates: false,
            aggregate_trade_metrics: false,
            update_spot_pressure: false,
        }
    }

    const fn should_update_spot_pressure(self) -> bool {
        self.update_spot_pressure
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
            exchange_trade_count: aggregate_trade_count(st.first_trade_id, st.last_trade_id),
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
            exchange_trade_count: aggregate_trade_count(pt.first_trade_id, pt.last_trade_id),
        })
    }
}

fn aggregate_trade_count(first: Option<u64>, last: Option<u64>) -> u64 {
    match (first, last) {
        (Some(first), Some(last)) if last >= first => last - first + 1,
        _ => 1,
    }
}

// === Shared State ===
pub struct BinanceContext {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub latest_spot_price: Arc<Mutex<f64>>,
    pub latest_mark_price: Arc<Mutex<f64>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub book_ticker_storage: Arc<BookTickerStorage>,
    pub live_tx: broadcast::Sender<String>,
    pub relative_tx: broadcast::Sender<String>,
    pub volume_profile: Arc<Mutex<VolumeProfile>>,
    pub metrics: Arc<MetricsCollector>,
    pub api_breaker: Arc<CircuitBreaker>,
    pub rate_limiter: Arc<RateLimiterManager>,
    pub spot_fetcher: Arc<HistoricalDataFetcher>,
    pub futures_fetcher: Arc<HistoricalDataFetcher>,
    pub binance: BinanceConfig,
    pub book_balance_range_pct: f64,
    pub daily_reconciliation_settings: DailyReconciliationSettings,
    pub last_daily_backfill: Arc<Mutex<Option<NaiveDate>>>,
    pub daily_backfill_in_progress: Arc<Mutex<bool>>,
    pub last_broadcast_time: Arc<Mutex<u64>>,
    pub daily_reconciliation_task_started: AtomicBool,
    pub pipeline_buffer_size: usize,
    pub shutdown_rx: watch::Receiver<bool>,
    pub last_spot_book_ticker_ts: AtomicU64,
    pub last_futures_book_ticker_ts: AtomicU64,
    pub last_mark_price_ts: AtomicU64,
    pub last_open_interest_ts: AtomicU64,
    pub last_spot_ping_ts: AtomicU64,
    pub last_spot_pong_ts: AtomicU64,
    pub last_futures_ping_ts: AtomicU64,
    pub last_futures_pong_ts: AtomicU64,
    pub last_spot_book_backfill_ts: AtomicU64,
    pub last_futures_book_backfill_ts: AtomicU64,
    pub last_mark_price_backfill_ts: AtomicU64,
    pub last_open_interest_backfill_ts: AtomicU64,
    pub last_volume_profile_broadcast_ts: AtomicU64,
}

/// Dependencies and settings required to construct the Binance ingestion context.
/// Keeping these named makes wiring changes explicit and avoids positional-argument mistakes.
pub struct BinanceContextArgs {
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub latest_spot_price: Arc<Mutex<f64>>,
    pub latest_mark_price: Arc<Mutex<f64>>,
    pub storage: Arc<Mutex<DataStorage>>,
    pub futures_storage: Arc<Mutex<DataStorage>>,
    pub book_ticker_storage: Arc<BookTickerStorage>,
    pub live_tx: broadcast::Sender<String>,
    pub relative_tx: broadcast::Sender<String>,
    pub volume_profile: Arc<Mutex<VolumeProfile>>,
    pub metrics: Arc<MetricsCollector>,
    pub api_breaker: Arc<CircuitBreaker>,
    pub rate_limiter: Arc<RateLimiterManager>,
    pub spot_fetcher: Arc<HistoricalDataFetcher>,
    pub futures_fetcher: Arc<HistoricalDataFetcher>,
    pub binance: BinanceConfig,
    pub book_balance_range_pct: f64,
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
            latest_spot_price,
            latest_mark_price,
            storage,
            futures_storage,
            book_ticker_storage,
            live_tx,
            relative_tx,
            volume_profile,
            metrics,
            api_breaker,
            rate_limiter,
            spot_fetcher,
            futures_fetcher,
            binance,
            book_balance_range_pct,
            daily_reconciliation_settings,
            pipeline_buffer_size,
            shutdown_rx,
        } = args;
        Self {
            builder,
            buffer,
            latest_spot_price,
            latest_mark_price,
            storage,
            futures_storage,
            book_ticker_storage,
            live_tx,
            relative_tx,
            volume_profile,
            metrics,
            api_breaker,
            rate_limiter,
            spot_fetcher,
            futures_fetcher,
            binance,
            book_balance_range_pct,
            daily_reconciliation_settings,
            last_daily_backfill: Arc::new(Mutex::new(None)),
            daily_backfill_in_progress: Arc::new(Mutex::new(false)),
            last_broadcast_time: Arc::new(Mutex::new(0)),
            daily_reconciliation_task_started: AtomicBool::new(false),
            pipeline_buffer_size,
            shutdown_rx,
            last_spot_book_ticker_ts: AtomicU64::new(0),
            last_futures_book_ticker_ts: AtomicU64::new(0),
            last_mark_price_ts: AtomicU64::new(0),
            last_open_interest_ts: AtomicU64::new(0),
            last_spot_ping_ts: AtomicU64::new(0),
            last_spot_pong_ts: AtomicU64::new(0),
            last_futures_ping_ts: AtomicU64::new(0),
            last_futures_pong_ts: AtomicU64::new(0),
            last_spot_book_backfill_ts: AtomicU64::new(0),
            last_futures_book_backfill_ts: AtomicU64::new(0),
            last_mark_price_backfill_ts: AtomicU64::new(0),
            last_open_interest_backfill_ts: AtomicU64::new(0),
            last_volume_profile_broadcast_ts: AtomicU64::new(0),
        }
    }
}

// Rate limiting for broadcasts
const MIN_BROADCAST_INTERVAL_MS: u64 = 50;
const BOOK_TICKER_STALE_MS: u64 = 30_000;
const BOOK_TICKER_BACKFILL_COOLDOWN_MS: u64 = 60_000;
const BOOK_TICKER_HISTORY_LOOKBACK_MS: u64 = 15 * 60 * 1000;
const MARK_PRICE_STALE_MS: u64 = 30_000;
const MARK_PRICE_BACKFILL_COOLDOWN_MS: u64 = 60_000;
const MARK_PRICE_LOOKBACK_MS: u64 = 30 * 60 * 1000;
const OPEN_INTEREST_STALE_MS: u64 = 120_000;
const STORED_TRADE_GAP_THRESHOLD_MS: u64 = 60_000;

fn wire_time(timestamp: u64) -> u64 {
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

// Buffer management
#[cfg(test)]
const PRIMARY_SYMBOL: &str = "BTCUSDT";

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
                    if envelope.policy.persist {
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
                        let mut latest = ctx_aggregate.latest_spot_price.lock().await;
                        *latest = trade.price;
                    }

                    let mut builder = ctx_aggregate.builder.lock().await;
                    let mut buffer = ctx_aggregate.buffer.lock().await;

                    if let Some(mut total_data) = builder.process_trade_with_spot_pressure(
                        trade.price,
                        trade.quantity,
                        !trade.is_buyer_maker,
                        trade.timestamp,
                        TradeType::Spot,
                        envelope.policy.should_update_spot_pressure(),
                    ) {
                        total_data.candle.spot_close = trade.price;
                        let recalculated = buffer.push(total_data.clone());

                        if recalculated && envelope.policy.broadcast_live_updates {
                            send_relative_ranges(&ctx_aggregate, &buffer).await;
                        }

                        debug!(
                            "[SPOT] Pushed new TotalData for current_time={} with spot_close={}",
                            total_data.current_time, total_data.candle.spot_close
                        );
                    }

                    if let (true, Some(mut current_data)) = (
                        envelope.policy.broadcast_live_updates,
                        builder.get_current_candle_data(),
                    ) {
                        current_data = buffer.calculate_relative_values(current_data);
                        let pressure = current_data.spot_pressure;
                        let pressure_msg = WebSocketMessage::SpotPressureUpdate {
                            time: wire_time(trade.timestamp),
                            value: pressure.value,
                            volatility_k: pressure.volatility_k,
                            mid_price: pressure.mid_price,
                        };
                        if let Ok(json) = pressure_msg.to_json() {
                            let _ = ctx_aggregate.live_tx.send(json);
                        }
                    }

                    ctx_aggregate.metrics.record_trade("spot", timer.elapsed_micros() as f64);
                }
            }
        }
    });

    pipeline
}

fn parse_mark_price_update(value: &Value) -> Option<MarkPriceUpdate> {
    let price_value = value
        .get("p")
        .or_else(|| value.get("markPrice"))
        .or_else(|| value.get("price"))?;

    let price = match price_value {
        Value::String(text) => text.parse::<f64>().ok()?,
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    let index_price = value
        .get("i")
        .or_else(|| value.get("indexPrice"))
        .and_then(parse_value_f64)
        .filter(|value| *value > 0.0);

    let timestamp_ms = value
        // In Binance mark-price events `E` is the observation time while `T` is the next
        // funding time. Prefer the event time so the basis lands on the active candle.
        .get("E")
        .or_else(|| value.get("time"))
        .or_else(|| value.get("T"))
        .and_then(|value| value.as_u64())
        .unwrap_or_else(current_unix_time);

    Some(MarkPriceUpdate {
        price,
        index_price,
        timestamp_ms,
    })
}

fn mark_index_basis_bps(mark_price: f64, index_price: f64) -> Option<f64> {
    if !mark_price.is_finite()
        || !index_price.is_finite()
        || mark_price <= 0.0
        || index_price <= 0.0
    {
        return None;
    }
    let basis_bps = (mark_price / index_price - 1.0) * 10_000.0;
    basis_bps.is_finite().then_some(basis_bps)
}

fn spawn_spot_book_ticker_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<BookTickerUpdate>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<BookTickerUpdate>(capacity);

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
                    let raw_ticker = match serde_json::from_value::<BookTicker>(value) {
                        Ok(ticker) => ticker,
                        Err(err) => {
                            warn!("[SPOT] Invalid book ticker payload: {}", err);
                            ctx_decode.metrics.record_ws_error("spot", "invalid_book_ticker_parse");
                            continue;
                        }
                    };
                    let bid = match raw_ticker.bid_price.parse::<f64>() {
                        Ok(bid) => bid,
                        Err(_) => {
                            ctx_decode.metrics.record_ws_error("spot", "invalid_book_ticker_bid");
                            continue;
                        }
                    };
                    let bid_qty = match raw_ticker.bid_quantity.parse::<f64>() {
                        Ok(bid_qty) => bid_qty,
                        Err(_) => {
                            ctx_decode
                                .metrics
                                .record_ws_error("spot", "invalid_book_ticker_bid_qty");
                            continue;
                        }
                    };
                    let ask = match raw_ticker.ask_price.parse::<f64>() {
                        Ok(ask) => ask,
                        Err(_) => {
                            ctx_decode.metrics.record_ws_error("spot", "invalid_book_ticker_ask");
                            continue;
                        }
                    };
                    let ask_qty = match raw_ticker.ask_quantity.parse::<f64>() {
                        Ok(ask_qty) => ask_qty,
                        Err(_) => {
                            ctx_decode
                                .metrics
                                .record_ws_error("spot", "invalid_book_ticker_ask_qty");
                            continue;
                        }
                    };
                    let timestamp_ms = raw_ticker.event_time.unwrap_or_else(current_unix_time);
                    if decoded_tx
                        .send(BookTickerUpdate {
                            bid,
                            ask,
                            bid_qty,
                            ask_qty,
                            timestamp_ms,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });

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
                msg = decoded_rx.recv() => {
                    let Some(update) = msg else { break; };
                    if update.bid <= 0.0
                        || update.ask <= 0.0
                        || update.bid > update.ask
                        || update.bid_qty < 0.0
                        || update.ask_qty < 0.0
                        || update.timestamp_ms == 0
                    {
                        ctx_validate
                            .metrics
                            .record_ws_error("spot", "invalid_book_ticker_data");
                        continue;
                    }
                    if validated_tx.send(update).await.is_err() {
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
                    let Some(update) = msg else { break; };
                    let mut builder = ctx_apply.builder.lock().await;
                    builder.update_order_book(update.bid, update.ask);
                    ctx_apply
                        .last_spot_book_ticker_ts
                        .store(update.timestamp_ms, Ordering::Relaxed);
                    if let Err(err) = ctx_apply.book_ticker_storage.store_snapshot(
                        BookTickerSnapshot::new(
                            update.timestamp_ms,
                            update.bid,
                            update.ask,
                            BookTickerMarket::Spot,
                        ),
                    ) {
                        warn!("[SPOT] Failed to persist book ticker snapshot: {}", err);
                    }
                    debug!("[SPOT] Updated order book: bid={:.2}, ask={:.2}", update.bid, update.ask);
                }
            }
        }
    });

    raw_tx
}

fn parse_depth_levels(levels: Vec<[String; 2]>) -> Result<Vec<DepthLevel>> {
    levels
        .into_iter()
        .map(|[price, quantity]| {
            let price = price
                .parse::<f64>()
                .map_err(|_| TradingError::InvalidTradeData("Invalid depth price".to_string()))?;
            let quantity = quantity.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid depth quantity".to_string())
            })?;
            Ok(DepthLevel::new(price, quantity))
        })
        .collect()
}

async fn fetch_spot_depth_snapshot(ctx: &BinanceContext) -> Result<DepthSnapshot> {
    const ENDPOINT: &str = "/api/v3/depth";
    ctx.rate_limiter.acquire(ENDPOINT).await?;
    let url = format!(
        "{}{ENDPOINT}?symbol={}&limit=5000",
        ctx.binance.spot_api_base_url.trim_end_matches('/'),
        ctx.binance.symbol
    );

    ctx.api_breaker
        .call(|| async {
            let started = Instant::now();
            let response = reqwest::Client::new()
                .get(&url)
                .timeout(Duration::from_secs(10))
                .send()
                .await
                .map_err(|err| TradingError::ApiError(format!("Depth snapshot failed: {err}")))?;
            let status = response.status();
            ctx.metrics.record_api_request(
                ENDPOINT,
                "GET",
                started.elapsed().as_millis() as f64,
                status.as_u16(),
            );
            if !status.is_success() {
                return Err(TradingError::ApiError(format!(
                    "Depth snapshot returned {status}"
                )));
            }
            let raw = response
                .json::<RawDepthSnapshot>()
                .await
                .map_err(|err| TradingError::ApiError(format!("Invalid depth snapshot: {err}")))?;
            Ok(DepthSnapshot {
                last_update_id: raw.last_update_id,
                bids: parse_depth_levels(raw.bids)?,
                asks: parse_depth_levels(raw.asks)?,
            })
        })
        .await
}

fn spawn_spot_depth_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<Value> {
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(pipeline_capacity(&ctx));
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        let mut book = LocalOrderBook::new();
        match fetch_spot_depth_snapshot(&ctx).await {
            Ok(snapshot) => book.replace(snapshot),
            Err(err) => warn!("[SPOT] Initial depth snapshot failed: {err}"),
        }

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) { break; }
                }
                msg = raw_rx.recv() => {
                    let Some(value) = msg else { break; };
                    let raw = match serde_json::from_value::<RawDepthUpdate>(value) {
                        Ok(raw) => raw,
                        Err(err) => {
                            warn!("[SPOT] Invalid depth update: {err}");
                            ctx.metrics.record_ws_error("spot", "invalid_depth_parse");
                            continue;
                        }
                    };
                    let update = match (parse_depth_levels(raw.bids), parse_depth_levels(raw.asks)) {
                        (Ok(bids), Ok(asks)) => DepthUpdate {
                            first_update_id: raw.first_update_id,
                            final_update_id: raw.final_update_id,
                            event_time_ms: raw.event_time_ms,
                            bids,
                            asks,
                        },
                        _ => {
                            ctx.metrics.record_ws_error("spot", "invalid_depth_level");
                            continue;
                        }
                    };

                    match book.apply(&update) {
                        ApplyOutcome::Applied => {
                            if let Some(balance) = book.balance(ctx.book_balance_range_pct) {
                                ctx.builder.lock().await.update_book_balance(balance.clone());
                                let message = WebSocketMessage::BookBalanceUpdate {
                                    time: update.event_time_ms,
                                    balance_pct: balance.balance_pct,
                                    total_bid_value: balance.total_bid_value,
                                    total_ask_value: balance.total_ask_value,
                                    mid_price: balance.mid_price,
                                };
                                if let Ok(json) = message.to_json() {
                                    let _ = ctx.live_tx.send(json);
                                }
                            }
                        }
                        ApplyOutcome::IgnoredStale => {}
                        outcome @ (ApplyOutcome::NotInitialized
                        | ApplyOutcome::SequenceGap { .. }) => {
                            match outcome {
                                ApplyOutcome::NotInitialized => {
                                    debug!("[SPOT] Initializing depth book from a fresh snapshot");
                                }
                                ApplyOutcome::SequenceGap { expected, received } => {
                                    counter!("data_gaps_detected_total", "stream" => "spot_depth")
                                        .increment(1);
                                    debug!(
                                        expected,
                                        received,
                                        "[SPOT] Depth sequence gap detected; refreshing snapshot"
                                    );
                                }
                                _ => unreachable!(),
                            }
                            match fetch_spot_depth_snapshot(&ctx).await {
                                Ok(snapshot) => book.replace(snapshot),
                                Err(err) => warn!("[SPOT] Depth resync failed: {err}"),
                            }
                        }
                    }
                }
            }
        }
    });
    raw_tx
}

fn spawn_futures_book_ticker_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<BookTickerUpdate>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<BookTickerUpdate>(capacity);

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
                    let raw_ticker = match serde_json::from_value::<BookTicker>(value) {
                        Ok(ticker) => ticker,
                        Err(err) => {
                            warn!("[FUTURES] Invalid book ticker payload: {}", err);
                            ctx_decode.metrics.record_ws_error("futures", "invalid_book_ticker_parse");
                            continue;
                        }
                    };
                    let bid = match raw_ticker.bid_price.parse::<f64>() {
                        Ok(bid) => bid,
                        Err(_) => {
                            ctx_decode.metrics.record_ws_error("futures", "invalid_book_ticker_bid");
                            continue;
                        }
                    };
                    let bid_qty = match raw_ticker.bid_quantity.parse::<f64>() {
                        Ok(bid_qty) => bid_qty,
                        Err(_) => {
                            ctx_decode
                                .metrics
                                .record_ws_error("futures", "invalid_book_ticker_bid_qty");
                            continue;
                        }
                    };
                    let ask = match raw_ticker.ask_price.parse::<f64>() {
                        Ok(ask) => ask,
                        Err(_) => {
                            ctx_decode.metrics.record_ws_error("futures", "invalid_book_ticker_ask");
                            continue;
                        }
                    };
                    let ask_qty = match raw_ticker.ask_quantity.parse::<f64>() {
                        Ok(ask_qty) => ask_qty,
                        Err(_) => {
                            ctx_decode
                                .metrics
                                .record_ws_error("futures", "invalid_book_ticker_ask_qty");
                            continue;
                        }
                    };
                    let timestamp_ms = raw_ticker.event_time.unwrap_or_else(current_unix_time);
                    if decoded_tx
                        .send(BookTickerUpdate {
                            bid,
                            ask,
                            bid_qty,
                            ask_qty,
                            timestamp_ms,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });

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
                msg = decoded_rx.recv() => {
                    let Some(update) = msg else { break; };
                    if update.bid <= 0.0
                        || update.ask <= 0.0
                        || update.bid > update.ask
                        || update.bid_qty < 0.0
                        || update.ask_qty < 0.0
                        || update.timestamp_ms == 0
                    {
                        ctx_validate
                            .metrics
                            .record_ws_error("futures", "invalid_book_ticker_data");
                        continue;
                    }
                    if validated_tx.send(update).await.is_err() {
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
                    let Some(update) = msg else { break; };
                    ctx_apply
                        .last_futures_book_ticker_ts
                        .store(update.timestamp_ms, Ordering::Relaxed);
                    if let Err(err) = ctx_apply.book_ticker_storage.store_snapshot(
                        BookTickerSnapshot::new(
                            update.timestamp_ms,
                            update.bid,
                            update.ask,
                            BookTickerMarket::Futures,
                        ),
                    ) {
                        warn!("[FUTURES] Failed to persist book ticker snapshot: {}", err);
                    }
                    debug!(
                        "[FUTURES] Book ticker: bid={:.2}, ask={:.2}",
                        update.bid,
                        update.ask
                    );
                }
            }
        }
    });

    raw_tx
}

fn spawn_mark_price_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<MarkPriceUpdate>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<MarkPriceUpdate>(capacity);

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
                    let Some(update) = parse_mark_price_update(&value) else {
                        ctx_decode.metrics.record_ws_error("futures", "invalid_mark_price_parse");
                        continue;
                    };
                    if decoded_tx.send(update).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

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
                msg = decoded_rx.recv() => {
                    let Some(update) = msg else { break; };
                    if update.price <= 0.0 {
                        ctx_validate.metrics.record_ws_error("futures", "invalid_mark_price");
                        continue;
                    }
                    if validated_tx.send(update).await.is_err() {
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
                    let Some(update) = msg else { break; };
                    {
                        let mut latest = ctx_apply.latest_mark_price.lock().await;
                        *latest = update.price;
                    }
                    ctx_apply
                        .last_mark_price_ts
                        .store(update.timestamp_ms, Ordering::Relaxed);
                    if let Some((index_price, basis_bps)) = update.index_price.and_then(|index_price| {
                        mark_index_basis_bps(update.price, index_price)
                            .map(|basis_bps| (index_price, basis_bps))
                    }) {
                        let candle_open_time = (update.timestamp_ms / 1000 / 60) * 60;
                        let premium = {
                            let mut buffer = ctx_apply.buffer.lock().await;
                            buffer.update_premium_for_candle(
                                candle_open_time,
                                basis_bps,
                                update.price,
                                index_price,
                            )
                        };
                        if let Some(premium) = premium {
                            let message = WebSocketMessage::PremiumUpdate {
                                time: wire_time(candle_open_time),
                                basis_bps: premium.basis_bps,
                                normalized_score: premium.normalized_score,
                                mark_price: premium.mark_price,
                                index_price: premium.index_price,
                            };
                            if let Ok(json) = message.to_json() {
                                let _ = ctx_apply.live_tx.send(json);
                            }
                        }
                    }
                    debug!(
                        "[FUTURES] Mark price update: {:.2} at {}",
                        update.price,
                        update.timestamp_ms
                    );
                }
            }
        }
    });

    raw_tx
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
                    {
                        let mut builder = ctx_apply.builder.lock().await;
                        builder.update_open_interest(sample.value);
                    }

                    let current_candle_start = {
                        let mut buffer = ctx_apply.buffer.lock().await;
                        let now = sample.timestamp_ms;
                        let current_candle_start = (now / 1000 / 60) * 60;
                        let recalculated =
                            buffer.update_open_interest_for_candle(current_candle_start, sample.value);
                        if recalculated {
                            send_relative_ranges(&ctx_apply, &buffer).await;
                        }
                        current_candle_start * 1000
                    };

                    broadcast_oi_update(&ctx_apply, current_candle_start, sample.value).await;
                }
            }
        }
    });

    raw_tx
}

fn spawn_liquidation_pipeline(ctx: Arc<BinanceContext>) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);

    let ctx_process = ctx.clone();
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
                    let event = match serde_json::from_value::<ForceOrderEvent>(value) {
                        Ok(event) => event,
                        Err(_) => {
                            ctx_process.metrics.record_ws_error("futures", "invalid_liquidation_parse");
                            continue;
                        }
                    };
                    let qty_str = event.order.filled_qty.as_deref().unwrap_or(&event.order.quantity);
                    let qty = match qty_str.parse::<f64>() {
                        Ok(qty) if qty > 0.0 => qty,
                        _ => {
                            ctx_process.metrics.record_ws_error("futures", "invalid_liquidation_qty");
                            continue;
                        }
                    };
                    let side = event.order.side.as_str();
                    let is_buy = side.eq_ignore_ascii_case("BUY");
                    let is_sell = side.eq_ignore_ascii_case("SELL");
                    if !is_buy && !is_sell {
                        ctx_process.metrics.record_ws_error("futures", "invalid_liquidation_side");
                        continue;
                    }
                    let average_price = event.order.average_price.as_deref()
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|price| *price > 0.0);
                    let order_price = event.order.price.as_deref()
                        .and_then(|value| value.parse::<f64>().ok())
                        .filter(|price| *price > 0.0);
                    let price = match average_price.or(order_price) {
                        Some(price) if price > 0.0 => price,
                        _ => {
                            ctx_process.metrics.record_ws_error("futures", "invalid_liquidation_price");
                            continue;
                        }
                    };
                    let quote_notional = qty * price;
                    let event_time_ms = event.event_time_ms.unwrap_or_else(current_unix_time);
                    let liquidation = {
                        let mut builder = ctx_process.builder.lock().await;
                        builder.process_liquidation(quote_notional, is_buy, event_time_ms)
                    };
                    let last_delta = if is_buy { quote_notional } else { -quote_notional };
                    let message = WebSocketMessage::LiquidationDeltaUpdate {
                        time: wire_time(event_time_ms),
                        cumulative_delta: liquidation.cumulative_delta,
                        buy_liquidations: liquidation.buy_liquidations,
                        sell_liquidations: liquidation.sell_liquidations,
                        last_delta,
                    };
                    if let Ok(json) = message.to_json() {
                        let _ = ctx_process.live_tx.send(json);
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

                    let profile_snapshot = {
                        let mut profile = ctx_persist.volume_profile.lock().await;
                        if profile.observe(trade.price, trade.quantity, trade.timestamp) {
                            let now = current_unix_time();
                            let last = ctx_persist
                                .last_volume_profile_broadcast_ts
                                .load(Ordering::Relaxed);
                            if now.saturating_sub(last) >= 1_000
                                && ctx_persist
                                    .last_volume_profile_broadcast_ts
                                    .compare_exchange(
                                        last,
                                        now,
                                        Ordering::Relaxed,
                                        Ordering::Relaxed,
                                    )
                                    .is_ok()
                            {
                                Some(profile.snapshot())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some(profile) = profile_snapshot {
                        let message = WebSocketMessage::VolumeProfileUpdate { profile };
                        if let Ok(json) = message.to_json() {
                            let _ = ctx_persist.live_tx.send(json);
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
                    let mut builder = ctx_aggregate.builder.lock().await;
                    let mut buffer = ctx_aggregate.buffer.lock().await;

                    if let Some(mut total_data) = builder.process_trade_counted(
                        trade.price,
                        trade.quantity,
                        !trade.is_buyer_maker,
                        trade.timestamp,
                        TradeType::Perp,
                        trade.exchange_trade_count,
                    ) {
                        let spot_price = {
                            let ls = ctx_aggregate.latest_spot_price.lock().await;
                            *ls
                        };
                        total_data.candle.spot_close = spot_price;
                        let recalculated = buffer.push(total_data.clone());

                        broadcast_all_updates(&ctx_aggregate, &total_data).await;

                        if recalculated {
                            send_relative_ranges(&ctx_aggregate, &buffer).await;
                        }

                        debug!(
                            "[PERP TRADE] Pushed new TotalData for current_time={} with {} trades",
                            total_data.current_time, total_data.tape.number_of_trades
                        );

                        ctx_aggregate.metrics.update_business_metrics(
                            total_data.candle.close,
                            total_data.imbalance.open_interest,
                            total_data.spot_pressure.value,
                            total_data.imbalance.perp_imbalance,
                        );
                    } else {
                        if let Some(current_data) = builder.get_current_candle_data() {
                            debug!(
                                "[FUTURES] Sending tape speed update: time={}, count={}, candle_close={}",
                                current_data.candle_open_time,
                                current_data.tape.number_of_trades,
                                current_data.candle.close
                            );
                            broadcast_tape_speed_update(
                                &ctx_aggregate,
                                current_data.candle_open_time,
                                current_data.tape.number_of_trades
                            ).await;
                        } else {
                            warn!("[FUTURES] No current candle data available for tape speed update");
                        }

                        let now = current_unix_time();
                        let mut last_broadcast = ctx_aggregate.last_broadcast_time.lock().await;

                        if now - *last_broadcast >= MIN_BROADCAST_INTERVAL_MS {
                            *last_broadcast = now;

                            if let Some(mut current_data) = builder.get_current_candle_data() {
                                current_data = buffer.calculate_relative_values(current_data);
                                broadcast_all_updates(&ctx_aggregate, &current_data).await;
                            }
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
                error!(
                    "Failed to reconcile previous day {} trades: {}",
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
    if !ctx.daily_reconciliation_settings.enabled {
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
            exchange_trade_count: 1,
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
        tape_speed: total_data.tape.number_of_trades,
    };

    if let Ok(json) = candle_msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }

    // Send imbalance update
    let imbalance_msg = WebSocketMessage::ImbalanceUpdate {
        time,
        value: total_data.imbalance.perp_imbalance,
        perp_delta: total_data.imbalance.perp_volume_delta,
        spot_delta: total_data.imbalance.spot_volume_delta,
    };

    if let Ok(json) = imbalance_msg.to_json() {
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

/// Broadcasts an open interest update
async fn broadcast_oi_update(ctx: &BinanceContext, time: u64, value: f64) {
    use crate::websocket::outbound::WebSocketMessage;

    let msg = WebSocketMessage::OpenInterestUpdate {
        time: wire_time(time),
        value,
    };

    if let Ok(json) = msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }
}

/// Broadcasts a tape speed update
async fn broadcast_tape_speed_update(ctx: &BinanceContext, time: u64, value: u64) {
    use crate::websocket::outbound::WebSocketMessage;

    let msg = WebSocketMessage::TapeSpeedUpdate {
        time: wire_time(time),
        value,
    };

    if let Ok(json) = msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }
}

/// Broadcasts relative value ranges to all connected frontend clients
async fn send_relative_ranges(
    ctx: &BinanceContext,
    buffer: &tokio::sync::MutexGuard<'_, RollingWeeklyData>,
) {
    use crate::websocket::outbound::{
        AbsoluteRange, PremiumScale, RangeValues, RelativeRanges, RelativeRangesPayload,
    };

    let ranges = buffer.get_current_ranges();

    let payload = RelativeRangesPayload {
        schema_version: WS_SCHEMA_VERSION,
        r#type: "relative_ranges".to_string(),
        ranges: RelativeRanges {
            tape_speed: RangeValues {
                min: ranges.tape_speed_min as f64,
                max: ranges.tape_speed_max as f64,
            },
            open_interest: RangeValues {
                min: ranges.oi_min,
                max: ranges.oi_max,
            },
            perp_imbalance: AbsoluteRange {
                max: ranges.perp_imbalance_max,
            },
            premium: PremiumScale {
                scale_bps: ranges.premium_scale_bps,
            },
        },
    };

    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = ctx.relative_tx.send(json);
        debug!("[RELATIVE] Sent min/max ranges to frontend for local calculation");
    }
}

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

            let client = reqwest::Client::new();
            let response = client
                .get(&url)
                .timeout(Duration::from_secs(ctx.binance.connection_timeout_secs))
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
                let client = reqwest::Client::new();
                let response = client
                    .get(&url)
                    .timeout(Duration::from_secs(ctx.binance.connection_timeout_secs))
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
                    batch_samples.push(OpenInterestSample {
                        value,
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

async fn fetch_mark_price_history(
    ctx: &BinanceContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<MarkPriceUpdate>> {
    let endpoint = "/fapi/v1/markPriceKlines";
    let mut current_start = start_time;
    let mut updates = Vec::new();

    while current_start <= end_time {
        let url = format!(
            "{}{}?symbol={}&interval=1m&startTime={}&endTime={}&limit=1000",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            endpoint,
            ctx.binance.symbol,
            current_start,
            end_time
        );

        ctx.rate_limiter.acquire(endpoint).await?;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let timer = PerfTimer::new("binance_api_mark_price_klines");
                let start = Instant::now();
                let client = reqwest::Client::new();
                let response = client
                    .get(&url)
                    .timeout(Duration::from_secs(5))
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
                        "Failed to fetch mark price history: {}",
                        response.status()
                    )));
                }

                let payload: Vec<Vec<Value>> = response
                    .json()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

                let mut batch_updates = Vec::with_capacity(payload.len());
                for row in payload {
                    let price = row.get(4).and_then(parse_value_f64);
                    let timestamp = row.get(6).or_else(|| row.first()).and_then(parse_value_u64);
                    if let (Some(price), Some(timestamp_ms)) = (price, timestamp) {
                        batch_updates.push(MarkPriceUpdate {
                            price,
                            index_price: None,
                            timestamp_ms,
                        });
                    }
                }

                timer.record_histogram("api_request_duration");
                Ok(batch_updates)
            })
            .await?;

        if batch.is_empty() {
            break;
        }

        let last_ts = batch
            .last()
            .map(|update| update.timestamp_ms)
            .unwrap_or(current_start);
        updates.extend(batch);

        if last_ts >= end_time || last_ts <= current_start {
            break;
        }
        current_start = last_ts.saturating_add(1);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    Ok(updates)
}

async fn fetch_premium_index_history(
    ctx: &BinanceContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<HistoricalPremium>> {
    const ENDPOINT: &str = "/fapi/v1/premiumIndexKlines";
    const PAGE_MINUTES: u64 = 1_000;
    const MINUTE_MS: u64 = 60_000;
    let mut current_start = start_time;
    let mut samples = Vec::new();

    while current_start <= end_time {
        let page_end = current_start
            .saturating_add(PAGE_MINUTES.saturating_mul(MINUTE_MS).saturating_sub(1))
            .min(end_time);
        let url = format!(
            "{}{}?symbol={}&interval=1m&startTime={}&endTime={}&limit=1000",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            ENDPOINT,
            ctx.binance.symbol,
            current_start,
            page_end
        );

        ctx.rate_limiter.acquire(ENDPOINT).await?;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let timer = PerfTimer::new("binance_api_premium_index_klines");
                let start = Instant::now();
                let response = reqwest::Client::new()
                    .get(&url)
                    .timeout(Duration::from_secs(5))
                    .send()
                    .await
                    .map_err(|error| TradingError::ApiError(format!("Request failed: {error}")))?;
                let status = response.status().as_u16();
                ctx.metrics.record_api_request(
                    ENDPOINT,
                    "GET",
                    start.elapsed().as_millis() as f64,
                    status,
                );
                if status == 429 {
                    return Err(TradingError::RateLimitExceeded(
                        "Binance premium-index history rate limit exceeded".to_string(),
                    ));
                }
                if !response.status().is_success() {
                    return Err(TradingError::ApiError(format!(
                        "Failed to fetch premium-index history: {}",
                        response.status()
                    )));
                }

                let payload: Vec<Vec<Value>> = response
                    .json()
                    .await
                    .map_err(|error| TradingError::ApiError(format!("Request failed: {error}")))?;
                let mut parsed = Vec::with_capacity(payload.len());
                for row in payload {
                    let timestamp_ms = row.first().and_then(parse_value_u64);
                    let close = row.get(4).and_then(parse_value_f64);
                    if let (Some(timestamp_ms), Some(close)) = (timestamp_ms, close) {
                        if close.is_finite() {
                            parsed.push(HistoricalPremium {
                                timestamp_ms,
                                basis_bps: close * 10_000.0,
                            });
                        }
                    }
                }
                timer.record_histogram("api_request_duration");
                Ok(parsed)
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
        current_start = last_ts.saturating_add(MINUTE_MS);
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
                let response = reqwest::Client::new()
                    .get(&url)
                    .timeout(Duration::from_secs(10))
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
                row.get(8).and_then(parse_value_u64),
                row.get(10).and_then(parse_value_f64),
            );
            let (
                Some(open),
                Some(high),
                Some(low),
                Some(close),
                Some(quote_volume),
                Some(number_of_trades),
                Some(taker_buy_quote_volume),
            ) = values
            else {
                continue;
            };
            if open <= 0.0
                || high < open.max(close)
                || low > open.min(close)
                || low <= 0.0
                || quote_volume < 0.0
                || taker_buy_quote_volume < 0.0
                || taker_buy_quote_volume > quote_volume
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
                    spot_close: 0.0,
                },
                number_of_trades,
                taker_buy_quote_volume,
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

async fn fetch_spot_price_klines(
    ctx: &BinanceContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<HistoricalMinute>> {
    const ENDPOINT: &str = "/api/v3/klines";
    const MINUTE_MS: u64 = 60_000;
    let mut current_start = start_time;
    let mut candles = Vec::new();

    while current_start <= end_time {
        let url = format!(
            "{}{}?symbol={}&interval=1m&startTime={}&endTime={}&limit=1000",
            ctx.spot_fetcher.api_base_url().trim_end_matches('/'),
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
                let response = reqwest::Client::new()
                    .get(&url)
                    .timeout(Duration::from_secs(10))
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
                        "Failed to fetch spot klines: {}",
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
                row.get(8).and_then(parse_value_u64),
                row.get(10).and_then(parse_value_f64),
            );
            let (
                Some(open),
                Some(high),
                Some(low),
                Some(close),
                Some(quote_volume),
                Some(number_of_trades),
                Some(taker_buy_quote_volume),
            ) = values
            else {
                continue;
            };
            if open <= 0.0
                || high < open.max(close)
                || low > open.min(close)
                || low <= 0.0
                || quote_volume < 0.0
                || taker_buy_quote_volume < 0.0
                || taker_buy_quote_volume > quote_volume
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
                    spot_close: close,
                },
                number_of_trades,
                taker_buy_quote_volume,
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
    let start_time = {
        let builder = ctx.builder.lock().await;
        builder.session_start_for(end_time)
    };
    let (futures_result, spot_result, oi_result, premium_result) = tokio::join!(
        fetch_futures_price_klines(ctx, start_time, end_time),
        fetch_spot_price_klines(ctx, start_time, end_time),
        fetch_open_interest_history(ctx, start_time, end_time),
        fetch_premium_index_history(ctx, start_time, end_time),
    );
    let futures = futures_result?;
    if futures.is_empty() {
        return Err(TradingError::ApiError(
            "Binance returned no closed futures klines for chart bootstrap".to_string(),
        ));
    }
    let spot = spot_result.unwrap_or_else(|error| {
        warn!(%error, "spot kline history unavailable; paired metrics will remain absent");
        Vec::new()
    });
    let open_interest: Vec<HistoricalOpenInterest> = oi_result
        .unwrap_or_else(|error| {
            warn!(%error, "open-interest history unavailable; historical OI will remain absent");
            Vec::new()
        })
        .into_iter()
        .map(|sample| HistoricalOpenInterest {
            timestamp_ms: sample.timestamp_ms,
            value: sample.value,
        })
        .collect();
    let premium_index = premium_result.unwrap_or_else(|error| {
        warn!(%error, "premium-index history unavailable; historical premium will remain absent");
        Vec::new()
    });

    let latest_close = futures
        .last()
        .map(|minute| minute.candle.close)
        .unwrap_or(0.0);
    let latest_spot_close = spot.last().map(|minute| minute.candle.close).unwrap_or(0.0);
    let remote_rows = {
        let mut builder = ctx.builder.lock().await;
        builder.enriched_history_snapshot(&futures, &spot, &open_interest, &premium_index)
    };
    let data_dir = {
        let storage = ctx.storage.lock().await;
        storage.data_dir()
    };
    let path = crate::history_state::minute_rows_path(&data_dir, start_time);
    let mut persisted = crate::history_state::load(&path, start_time).unwrap_or_else(|error| {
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
    if latest_close > 0.0 {
        *ctx.latest_mark_price.lock().await = latest_close;
    }
    if latest_spot_close > 0.0 {
        *ctx.latest_spot_price.lock().await = latest_spot_close;
    }
    Ok(count)
}

async fn fetch_spot_book_ticker(ctx: &BinanceContext) -> Result<BookTickerUpdate> {
    #[derive(Deserialize)]
    struct BookTickerResponse {
        #[serde(rename = "bidPrice")]
        bid_price: String,
        #[serde(rename = "bidQty")]
        bid_qty: String,
        #[serde(rename = "askPrice")]
        ask_price: String,
        #[serde(rename = "askQty")]
        ask_qty: String,
    }

    let endpoint = "/api/v3/ticker/bookTicker";
    let url = format!(
        "{}{}?symbol={}",
        ctx.spot_fetcher.api_base_url().trim_end_matches('/'),
        endpoint,
        ctx.binance.symbol
    );

    ctx.rate_limiter.acquire(endpoint).await?;
    ctx.api_breaker
        .call(|| async {
            let timer = PerfTimer::new("binance_api_spot_book_ticker");
            let start = Instant::now();
            let client = reqwest::Client::new();
            let response = client
                .get(&url)
                .timeout(Duration::from_secs(5))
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
                    "Failed to fetch spot book ticker: {}",
                    response.status()
                )));
            }

            let payload: BookTickerResponse = response
                .json()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let bid = payload.bid_price.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid spot bid price".to_string())
            })?;
            let bid_qty = payload.bid_qty.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid spot bid quantity".to_string())
            })?;
            let ask = payload.ask_price.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid spot ask price".to_string())
            })?;
            let ask_qty = payload.ask_qty.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid spot ask quantity".to_string())
            })?;

            timer.record_histogram("api_request_duration");
            Ok(BookTickerUpdate {
                bid,
                ask,
                bid_qty,
                ask_qty,
                timestamp_ms: current_unix_time(),
            })
        })
        .await
}

async fn fetch_futures_book_ticker(ctx: &BinanceContext) -> Result<BookTickerUpdate> {
    #[derive(Deserialize)]
    struct BookTickerResponse {
        #[serde(rename = "bidPrice")]
        bid_price: String,
        #[serde(rename = "bidQty")]
        bid_qty: String,
        #[serde(rename = "askPrice")]
        ask_price: String,
        #[serde(rename = "askQty")]
        ask_qty: String,
    }

    let endpoint = "/fapi/v1/ticker/bookTicker";
    let url = format!(
        "{}{}?symbol={}",
        ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
        endpoint,
        ctx.binance.symbol
    );

    ctx.rate_limiter.acquire(endpoint).await?;
    ctx.api_breaker
        .call(|| async {
            let timer = PerfTimer::new("binance_api_futures_book_ticker");
            let start = Instant::now();
            let client = reqwest::Client::new();
            let response = client
                .get(&url)
                .timeout(Duration::from_secs(5))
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
                    "Failed to fetch futures book ticker: {}",
                    response.status()
                )));
            }

            let payload: BookTickerResponse = response
                .json()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let bid = payload.bid_price.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid futures bid price".to_string())
            })?;
            let bid_qty = payload.bid_qty.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid futures bid quantity".to_string())
            })?;
            let ask = payload.ask_price.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid futures ask price".to_string())
            })?;
            let ask_qty = payload.ask_qty.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid futures ask quantity".to_string())
            })?;

            timer.record_histogram("api_request_duration");
            Ok(BookTickerUpdate {
                bid,
                ask,
                bid_qty,
                ask_qty,
                timestamp_ms: current_unix_time(),
            })
        })
        .await
}

async fn fetch_mark_price(ctx: &BinanceContext) -> Result<MarkPriceUpdate> {
    #[derive(Deserialize)]
    struct MarkPriceResponse {
        #[serde(rename = "markPrice")]
        mark_price: String,
        #[serde(rename = "indexPrice")]
        index_price: String,
        #[serde(rename = "time")]
        time: Option<u64>,
    }

    let endpoint = "/fapi/v1/premiumIndex";
    let url = format!(
        "{}{}?symbol={}",
        ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
        endpoint,
        ctx.binance.symbol
    );

    ctx.rate_limiter.acquire(endpoint).await?;
    ctx.api_breaker
        .call(|| async {
            let timer = PerfTimer::new("binance_api_mark_price");
            let start = Instant::now();
            let client = reqwest::Client::new();
            let response = client
                .get(&url)
                .timeout(Duration::from_secs(5))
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
                    "Failed to fetch mark price: {}",
                    response.status()
                )));
            }

            let payload: MarkPriceResponse = response
                .json()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let price = payload
                .mark_price
                .parse::<f64>()
                .map_err(|_| TradingError::InvalidTradeData("Invalid mark price".to_string()))?;
            let timestamp_ms = payload.time.unwrap_or_else(current_unix_time);
            let index_price = payload
                .index_price
                .parse::<f64>()
                .map_err(|_| TradingError::InvalidTradeData("Invalid index price".to_string()))?;

            timer.record_histogram("api_request_duration");
            Ok(MarkPriceUpdate {
                price,
                index_price: Some(index_price),
                timestamp_ms,
            })
        })
        .await
}

async fn seed_spot_book_ticker(ctx: Arc<BinanceContext>, book_ticker_tx: mpsc::Sender<Value>) {
    let now = current_unix_time();
    let storage = ctx.book_ticker_storage.clone();
    let recent_snapshot = tokio::task::spawn_blocking(move || {
        storage.load_latest_before(
            BookTickerMarket::Spot,
            now.saturating_sub(BOOK_TICKER_STALE_MS),
            now,
        )
    })
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();

    if let Some(snapshot) = recent_snapshot {
        let payload = make_book_ticker_payload(BookTickerUpdate {
            bid: snapshot.bid,
            ask: snapshot.ask,
            bid_qty: 0.0,
            ask_qty: 0.0,
            timestamp_ms: snapshot.timestamp_ms,
        });
        match book_ticker_tx.try_send(payload) {
            Ok(()) => return,
            Err(mpsc::error::TrySendError::Full(_)) => {
                counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "book_ticker_seed").increment(1);
                return;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                report_pipeline_closed(&ctx, "spot_book_ticker_seed");
                return;
            }
        }
    }

    match fetch_spot_book_ticker(&ctx).await {
        Ok(update) => {
            let payload = make_book_ticker_payload(update);
            match book_ticker_tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "book_ticker_seed").increment(1);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    report_pipeline_closed(&ctx, "spot_book_ticker_seed");
                }
            }
        }
        Err(e) => warn!("[SPOT] Failed to seed book ticker: {}", e),
    }
}

async fn seed_futures_book_ticker(ctx: Arc<BinanceContext>, book_ticker_tx: mpsc::Sender<Value>) {
    let now = current_unix_time();
    let storage = ctx.book_ticker_storage.clone();
    let recent_snapshot = tokio::task::spawn_blocking(move || {
        storage.load_latest_before(
            BookTickerMarket::Futures,
            now.saturating_sub(BOOK_TICKER_STALE_MS),
            now,
        )
    })
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();

    if let Some(snapshot) = recent_snapshot {
        let payload = make_book_ticker_payload(BookTickerUpdate {
            bid: snapshot.bid,
            ask: snapshot.ask,
            bid_qty: 0.0,
            ask_qty: 0.0,
            timestamp_ms: snapshot.timestamp_ms,
        });
        match book_ticker_tx.try_send(payload) {
            Ok(()) => return,
            Err(mpsc::error::TrySendError::Full(_)) => {
                counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "book_ticker_seed").increment(1);
                return;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                report_pipeline_closed(&ctx, "futures_book_ticker_seed");
                return;
            }
        }
    }

    match fetch_futures_book_ticker(&ctx).await {
        Ok(update) => {
            let payload = make_book_ticker_payload(update);
            match book_ticker_tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "book_ticker_seed").increment(1);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    report_pipeline_closed(&ctx, "futures_book_ticker_seed");
                }
            }
        }
        Err(e) => warn!("[FUTURES] Failed to seed book ticker: {}", e),
    }
}

async fn seed_mark_price(ctx: Arc<BinanceContext>, mark_price_tx: mpsc::Sender<Value>) {
    match fetch_mark_price(&ctx).await {
        Ok(update) => {
            let payload = make_mark_price_payload(update);
            match mark_price_tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "mark_price_seed").increment(1);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    report_pipeline_closed(&ctx, "futures_mark_price_seed");
                }
            }
        }
        Err(e) => warn!("[FUTURES] Failed to seed mark price: {}", e),
    }
}

fn spawn_mark_index_poll(ctx: Arc<BinanceContext>, mark_price_tx: mpsc::Sender<Value>) {
    let poll_interval = Duration::from_secs(ctx.binance.premium_poll_interval_secs);
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    spawn_detached(async move {
        let mut interval = tokio::time::interval(poll_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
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
            match fetch_mark_price(&ctx).await {
                Ok(update) => match mark_price_tx.try_send(make_mark_price_payload(update)) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "mark_index_poll").increment(1);
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        report_pipeline_closed(&ctx, "futures_mark_index_poll");
                        break;
                    }
                },
                Err(error) => {
                    ctx.metrics
                        .record_ws_error("futures", "mark_index_poll_failed");
                    debug!(%error, "live mark/index REST fallback failed");
                }
            }
        }
    });
}

fn make_book_ticker_payload(update: BookTickerUpdate) -> Value {
    json!({
        "b": update.bid.to_string(),
        "B": update.bid_qty.to_string(),
        "a": update.ask.to_string(),
        "A": update.ask_qty.to_string(),
        "E": update.timestamp_ms
    })
}

fn make_mark_price_payload(update: MarkPriceUpdate) -> Value {
    json!({
        "markPrice": update.price.to_string(),
        "indexPrice": update.index_price.map(|price| price.to_string()),
        "time": update.timestamp_ms
    })
}

async fn backfill_spot_book_ticker(ctx: Arc<BinanceContext>, book_ticker_tx: mpsc::Sender<Value>) {
    let now = current_unix_time();
    let last_update = ctx.last_spot_book_ticker_ts.load(Ordering::Relaxed);
    let start_ms = if last_update > 0 {
        last_update.saturating_sub(1000)
    } else {
        now.saturating_sub(BOOK_TICKER_HISTORY_LOOKBACK_MS)
    };

    let storage = ctx.book_ticker_storage.clone();
    let snapshot = tokio::task::spawn_blocking(move || {
        storage.load_latest_before(BookTickerMarket::Spot, start_ms, now)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();

    if let Some(snapshot) = snapshot {
        let timestamp_ms = snapshot.timestamp_ms;
        let payload = make_book_ticker_payload(BookTickerUpdate {
            bid: snapshot.bid,
            ask: snapshot.ask,
            bid_qty: 0.0,
            ask_qty: 0.0,
            timestamp_ms,
        });
        if book_ticker_tx.send(payload).await.is_err() {
            report_pipeline_closed(&ctx, "spot_book_ticker_backfill");
            return;
        }
        info!(
            timestamp_ms,
            "[SPOT] Restored latest book ticker from local history"
        );
        return;
    }

    match fetch_spot_book_ticker(&ctx).await {
        Ok(update) => {
            let payload = make_book_ticker_payload(update);
            match book_ticker_tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "book_ticker_backfill").increment(1);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    report_pipeline_closed(&ctx, "spot_book_ticker_backfill");
                }
            }
        }
        Err(e) => warn!("[SPOT] Failed to backfill book ticker: {}", e),
    }
}

async fn backfill_futures_book_ticker(
    ctx: Arc<BinanceContext>,
    book_ticker_tx: mpsc::Sender<Value>,
) {
    let now = current_unix_time();
    let last_update = ctx.last_futures_book_ticker_ts.load(Ordering::Relaxed);
    let start_ms = if last_update > 0 {
        last_update.saturating_sub(1000)
    } else {
        now.saturating_sub(BOOK_TICKER_HISTORY_LOOKBACK_MS)
    };

    let storage = ctx.book_ticker_storage.clone();
    let snapshot = tokio::task::spawn_blocking(move || {
        storage.load_latest_before(BookTickerMarket::Futures, start_ms, now)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();

    if let Some(snapshot) = snapshot {
        let timestamp_ms = snapshot.timestamp_ms;
        let payload = make_book_ticker_payload(BookTickerUpdate {
            bid: snapshot.bid,
            ask: snapshot.ask,
            bid_qty: 0.0,
            ask_qty: 0.0,
            timestamp_ms,
        });
        if book_ticker_tx.send(payload).await.is_err() {
            report_pipeline_closed(&ctx, "futures_book_ticker_backfill");
            return;
        }
        info!(
            timestamp_ms,
            "[FUTURES] Restored latest book ticker from local history"
        );
        return;
    }

    match fetch_futures_book_ticker(&ctx).await {
        Ok(update) => {
            let payload = make_book_ticker_payload(update);
            match book_ticker_tx.try_send(payload) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "book_ticker_backfill").increment(1);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    report_pipeline_closed(&ctx, "futures_book_ticker_backfill");
                }
            }
        }
        Err(e) => warn!("[FUTURES] Failed to backfill book ticker: {}", e),
    }
}

async fn backfill_mark_price_range(
    ctx: Arc<BinanceContext>,
    mark_price_tx: mpsc::Sender<Value>,
    start_time: u64,
    end_time: u64,
) {
    match fetch_mark_price_history(&ctx, start_time, end_time).await {
        Ok(updates) => {
            if updates.is_empty() {
                return;
            }
            for update in updates {
                let payload = make_mark_price_payload(update);
                match mark_price_tx.try_send(payload) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "mark_price_backfill").increment(1);
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        report_pipeline_closed(&ctx, "futures_mark_price_backfill");
                        break;
                    }
                }
            }
        }
        Err(e) => warn!("[FUTURES] Failed to backfill mark price: {}", e),
    }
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

fn spawn_spot_book_ticker_backfill_monitor(
    ctx: Arc<BinanceContext>,
    book_ticker_tx: mpsc::Sender<Value>,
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
            let last_update = ctx.last_spot_book_ticker_ts.load(Ordering::Relaxed);
            if last_update != 0 && now.saturating_sub(last_update) < BOOK_TICKER_STALE_MS {
                continue;
            }

            if !should_attempt_backfill(
                &ctx.last_spot_book_backfill_ts,
                now,
                BOOK_TICKER_BACKFILL_COOLDOWN_MS,
            ) {
                continue;
            }

            backfill_spot_book_ticker(ctx.clone(), book_ticker_tx.clone()).await;
        }
    });
}

fn spawn_futures_book_ticker_backfill_monitor(
    ctx: Arc<BinanceContext>,
    book_ticker_tx: mpsc::Sender<Value>,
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
            let last_update = ctx.last_futures_book_ticker_ts.load(Ordering::Relaxed);
            if last_update != 0 && now.saturating_sub(last_update) < BOOK_TICKER_STALE_MS {
                continue;
            }

            if !should_attempt_backfill(
                &ctx.last_futures_book_backfill_ts,
                now,
                BOOK_TICKER_BACKFILL_COOLDOWN_MS,
            ) {
                continue;
            }

            backfill_futures_book_ticker(ctx.clone(), book_ticker_tx.clone()).await;
        }
    });
}

fn spawn_mark_price_backfill_monitor(ctx: Arc<BinanceContext>, mark_price_tx: mpsc::Sender<Value>) {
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
            let last_update = ctx.last_mark_price_ts.load(Ordering::Relaxed);
            if last_update != 0 && now.saturating_sub(last_update) < MARK_PRICE_STALE_MS {
                continue;
            }

            if !should_attempt_backfill(
                &ctx.last_mark_price_backfill_ts,
                now,
                MARK_PRICE_BACKFILL_COOLDOWN_MS,
            ) {
                continue;
            }

            let (start_time, end_time) =
                clamp_backfill_window(last_update, now, MARK_PRICE_LOOKBACK_MS);
            if start_time >= end_time {
                continue;
            }

            backfill_mark_price_range(ctx.clone(), mark_price_tx.clone(), start_time, end_time)
                .await;
        }
    });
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
    let book_ticker_tx = spawn_spot_book_ticker_pipeline(ctx.clone());
    let depth_tx = spawn_spot_depth_pipeline(ctx.clone());
    spawn_spot_book_ticker_backfill_monitor(ctx.clone(), book_ticker_tx.clone());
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
        {
            let ctx_seed = ctx.clone();
            let book_ticker_tx = book_ticker_tx.clone();
            spawn_detached(async move {
                seed_spot_book_ticker(ctx_seed, book_ticker_tx).await;
            });
        }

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
                                } else if stream_msg.stream.contains("@bookTicker") {
                                    match book_ticker_tx.try_send(stream_msg.data) {
                                        Ok(()) => {}
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "book_ticker").increment(1);
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => {
                                            report_pipeline_closed(&ctx, "spot_book_ticker");
                                            break;
                                        }
                                    }
                                } else if stream_msg.stream.contains("@depth") {
                                    match depth_tx.try_send(stream_msg.data) {
                                        Ok(()) => {}
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "depth").increment(1);
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => {
                                            report_pipeline_closed(&ctx, "spot_depth");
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
    // Subscribe to trade, book ticker, and mark price streams for complete data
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
    let book_ticker_tx = spawn_futures_book_ticker_pipeline(ctx.clone());
    let mark_price_tx = spawn_mark_price_pipeline(ctx.clone());
    let open_interest_tx = spawn_open_interest_pipeline(ctx.clone());
    let liquidation_tx = spawn_liquidation_pipeline(ctx.clone());
    spawn_futures_book_ticker_backfill_monitor(ctx.clone(), book_ticker_tx.clone());
    spawn_mark_price_backfill_monitor(ctx.clone(), mark_price_tx.clone());
    spawn_mark_index_poll(ctx.clone(), mark_price_tx.clone());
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
        {
            let ctx_seed = ctx.clone();
            let book_ticker_tx = book_ticker_tx.clone();
            spawn_detached(async move {
                seed_futures_book_ticker(ctx_seed, book_ticker_tx).await;
            });
        }
        {
            let ctx_seed = ctx.clone();
            let mark_price_tx = mark_price_tx.clone();
            spawn_detached(async move {
                seed_mark_price(ctx_seed, mark_price_tx).await;
            });
        }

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
                                        } else if stream_type.ends_with("@bookTicker") {
                                            match book_ticker_tx.try_send(data_field.clone()) {
                                                Ok(()) => {}
                                                Err(mpsc::error::TrySendError::Full(_)) => {
                                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "book_ticker").increment(1);
                                                }
                                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                                    report_pipeline_closed(&ctx, "futures_book_ticker");
                                                    break;
                                                }
                                            }
                                        } else if stream_type.ends_with("@markPrice") {
                                            match mark_price_tx.try_send(data_field.clone()) {
                                                Ok(()) => {}
                                                Err(mpsc::error::TrySendError::Full(_)) => {
                                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "mark_price").increment(1);
                                                }
                                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                                    report_pipeline_closed(&ctx, "futures_mark_price");
                                                    break;
                                                }
                                            }
                                        } else if stream_type.ends_with("@forceOrder") {
                                            match liquidation_tx.try_send(data_field.clone()) {
                                                Ok(()) => {}
                                                Err(mpsc::error::TrySendError::Full(_)) => {
                                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "liquidation").increment(1);
                                                }
                                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                                    report_pipeline_closed(&ctx, "futures_liquidation");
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DataManagementConfig;
    use crate::historical::MarketKind;
    use crate::math::types::Candle;
    use crate::math::volume_profile::VolumeProfile;
    use crate::storage::StorageSettings;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use tempfile::tempdir;
    use tokio::sync::Mutex;

    fn test_volume_profile() -> Arc<Mutex<VolumeProfile>> {
        Arc::new(Mutex::new(VolumeProfile::new(
            10.0,
            70.0,
            chrono::NaiveTime::from_hms_opt(13, 30, 0).unwrap(),
        )))
    }

    fn seeded_builder(price: f64) -> EnhancedCandlestickBuilder {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        builder.seed_price_history(&[Candle {
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 1.0,
            spot_close: 0.0,
        }]);
        builder
    }

    #[test]
    fn compressed_trade_ids_report_underlying_print_count() {
        assert_eq!(aggregate_trade_count(Some(10), Some(14)), 5);
        assert_eq!(aggregate_trade_count(Some(14), Some(10)), 1);
        assert_eq!(aggregate_trade_count(None, None), 1);
    }

    #[test]
    fn parses_synchronized_mark_and_index_prices() {
        let update = parse_mark_price_update(&json!({
            "p": "100120.50",
            "i": "100100.25",
            "E": 1_700_000_000_000u64,
            "T": 1_700_028_800_000u64
        }))
        .expect("valid mark-price event");

        assert_eq!(update.price, 100_120.50);
        assert_eq!(update.index_price, Some(100_100.25));
        assert_eq!(update.timestamp_ms, 1_700_000_000_000);
    }

    #[test]
    fn mark_index_basis_is_signed_and_rejects_invalid_prices() {
        let positive = mark_index_basis_bps(100.1, 100.0).unwrap();
        let negative = mark_index_basis_bps(99.9, 100.0).unwrap();

        assert!((positive - 10.0).abs() < 1e-9);
        assert!((negative + 10.0).abs() < 1e-9);
        assert!(mark_index_basis_bps(100.0, 0.0).is_none());
        assert!(mark_index_basis_bps(f64::NAN, 100.0).is_none());
    }

    #[test]
    fn classifies_non_positive_futures_trade_sentinels() {
        assert!(is_non_positive_trade_payload(
            &json!({ "p": "0", "q": "0" })
        ));
        assert!(is_non_positive_trade_payload(
            &json!({ "p": "1", "q": "0" })
        ));
        assert!(!is_non_positive_trade_payload(
            &json!({ "p": "1", "q": "2" })
        ));
        assert!(!is_non_positive_trade_payload(
            &json!({ "event": "not-a-trade" })
        ));
    }

    #[test]
    fn open_interest_pages_are_bounded_to_the_api_limit() {
        let start = 1_700_000_000_000;
        let week_end = start + 7 * 24 * 60 * 60 * 1_000;
        assert_eq!(
            open_interest_page_end(start, week_end),
            start + OPEN_INTEREST_PERIOD_MS * OPEN_INTEREST_PAGE_LIMIT - 1
        );

        let short_end = start + 60 * 60 * 1_000;
        assert_eq!(open_interest_page_end(start, short_end), short_end);
    }

    #[test]
    fn stored_trade_gap_summary_reports_only_material_gaps() {
        let trade = |timestamp| StoredTrade::new(10_000, 100, false, timestamp);
        let trades = vec![trade(1_000), trade(61_000), trade(121_001), trade(221_001)];

        assert_eq!(
            summarize_stored_trade_gaps(&trades),
            StoredTradeGapSummary {
                count: 2,
                largest_gap_ms: 100_000,
            }
        );
    }

    #[test]
    fn stored_trade_gap_summary_handles_empty_and_out_of_order_input() {
        assert_eq!(
            summarize_stored_trade_gaps(&[]),
            StoredTradeGapSummary::default()
        );

        let trades = vec![
            StoredTrade::new(10_000, 100, false, 120_000),
            StoredTrade::new(10_000, 100, false, 60_000),
        ];
        assert_eq!(
            summarize_stored_trade_gaps(&trades),
            StoredTradeGapSummary::default()
        );
    }

    #[tokio::test]
    async fn test_spot_pipeline_end_to_end() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();
        let storage = Arc::new(Mutex::new(storage));
        let futures_storage = Arc::new(Mutex::new(
            DataStorage::new(
                dir.path().join("futures"),
                StorageSettings {
                    buffer_size: 16,
                    flush_interval_secs: 1,
                    fsync_on_flush: false,
                },
            )
            .unwrap(),
        ));
        let book_ticker_storage = Arc::new(
            BookTickerStorage::new(
                dir.path(),
                StorageSettings {
                    buffer_size: 16,
                    flush_interval_secs: 1,
                    fsync_on_flush: false,
                },
            )
            .unwrap(),
        );

        let metrics = Arc::new(MetricsCollector::new());
        let breaker = Arc::new(CircuitBreaker::new("test"));
        let limiter = Arc::new(RateLimiterManager::new_binance());
        let spot_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));
        let futures_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Futures,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));

        let builder = Arc::new(Mutex::new(seeded_builder(100.0)));
        let buffer = Arc::new(Mutex::new(RollingWeeklyData::new()));
        let latest_spot_price = Arc::new(Mutex::new(0.0));
        let latest_mark_price = Arc::new(Mutex::new(0.0));
        let (live_tx, _) = broadcast::channel(16);
        let (relative_tx, _) = broadcast::channel(16);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let daily_settings = DailyReconciliationSettings::from_config(&DataManagementConfig {
            enable_daily_reconciliation: false,
            daily_publish_time_utc: "10:00".to_string(),
            publish_grace_minutes: 5,
        });

        let ctx = Arc::new(BinanceContext::new(BinanceContextArgs {
            builder,
            buffer: buffer.clone(),
            latest_spot_price,
            latest_mark_price,
            storage: storage.clone(),
            futures_storage,
            volume_profile: test_volume_profile(),
            book_ticker_storage: book_ticker_storage.clone(),
            live_tx: live_tx.clone(),
            relative_tx,
            metrics,
            api_breaker: breaker,
            rate_limiter: limiter,
            spot_fetcher,
            futures_fetcher,
            binance: crate::config::Config::default().binance,
            book_balance_range_pct: 5.0,
            daily_reconciliation_settings: daily_settings,
            pipeline_buffer_size: 16,
            shutdown_rx,
        }));

        let connection_manager = Arc::new(ConnectionManager::with_config(
            "wss://example.com",
            "SPOT",
            PRIMARY_SYMBOL,
            ctx.spot_fetcher.clone(),
            ReconnectionConfig::default(),
        ));
        let trade_pipeline = spawn_spot_trade_pipeline(ctx.clone(), connection_manager);

        let mut live_rx = live_tx.subscribe();
        let t0 = 1_700_000_000_000u64;
        let t1 = t0 + 10_000;
        let t2 = t0 + 70_000;

        trade_pipeline
            .try_send_raw(serde_json::json!({
                "p": "100.0",
                "q": "0.5",
                "m": false,
                "T": t0,
            }))
            .unwrap();
        trade_pipeline
            .try_send_raw(serde_json::json!({
                "p": "101.0",
                "q": "0.4",
                "m": true,
                "T": t1,
            }))
            .unwrap();

        let live_msg = tokio::time::timeout(Duration::from_secs(1), live_rx.recv())
            .await
            .expect("timed out waiting for live broadcast")
            .unwrap();
        let live_json: Value = serde_json::from_str(&live_msg).unwrap();
        assert_eq!(live_json["type"], "spot_pressure");

        trade_pipeline
            .try_send_raw(serde_json::json!({
                "p": "102.0",
                "q": "0.6",
                "m": false,
                "T": t2,
            }))
            .unwrap();

        tokio::time::sleep(Duration::from_millis(200)).await;
        let buffer_len = { buffer.lock().await.len() };
        assert_eq!(buffer_len, 1);

        let stored = {
            let guard = storage.lock().await;
            guard.stats().total_trades.load(Ordering::Relaxed)
        };
        assert_eq!(stored, 3);

        trade_pipeline
            .send_prepared(
                Trade {
                    price: 50.0,
                    quantity: 1.0,
                    is_buyer_maker: false,
                    timestamp: t0.saturating_sub(1_000),
                    exchange_trade_count: 1,
                },
                TradeIngestPolicy::backfill(),
            )
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(*ctx.latest_spot_price.lock().await, 102.0);
        assert_eq!(buffer.lock().await.len(), 1);
        let stored_after_backfill = {
            let guard = storage.lock().await;
            guard.stats().total_trades.load(Ordering::Relaxed)
        };
        assert_eq!(stored_after_backfill, 4);

        let _ = shutdown_tx.send(true);
    }

    #[tokio::test]
    async fn test_spot_pipeline_recorded_payload_replay() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();
        let storage = Arc::new(Mutex::new(storage));
        let futures_storage = Arc::new(Mutex::new(
            DataStorage::new(
                dir.path().join("futures"),
                StorageSettings {
                    buffer_size: 16,
                    flush_interval_secs: 1,
                    fsync_on_flush: false,
                },
            )
            .unwrap(),
        ));
        let book_ticker_storage = Arc::new(
            BookTickerStorage::new(
                dir.path(),
                StorageSettings {
                    buffer_size: 16,
                    flush_interval_secs: 1,
                    fsync_on_flush: false,
                },
            )
            .unwrap(),
        );

        let metrics = Arc::new(MetricsCollector::new());
        let breaker = Arc::new(CircuitBreaker::new("test"));
        let limiter = Arc::new(RateLimiterManager::new_binance());
        let spot_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));
        let futures_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Futures,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));

        let builder = Arc::new(Mutex::new(seeded_builder(100.0)));
        let buffer = Arc::new(Mutex::new(RollingWeeklyData::new()));
        let latest_spot_price = Arc::new(Mutex::new(0.0));
        let latest_mark_price = Arc::new(Mutex::new(0.0));
        let (live_tx, _) = broadcast::channel(16);
        let (relative_tx, _) = broadcast::channel(16);
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);

        let daily_settings = DailyReconciliationSettings::from_config(&DataManagementConfig {
            enable_daily_reconciliation: false,
            daily_publish_time_utc: "10:00".to_string(),
            publish_grace_minutes: 5,
        });

        let ctx = Arc::new(BinanceContext::new(BinanceContextArgs {
            builder,
            buffer: buffer.clone(),
            latest_spot_price,
            latest_mark_price,
            storage: storage.clone(),
            futures_storage,
            volume_profile: test_volume_profile(),
            book_ticker_storage: book_ticker_storage.clone(),
            live_tx: live_tx.clone(),
            relative_tx,
            metrics,
            api_breaker: breaker,
            rate_limiter: limiter,
            spot_fetcher,
            futures_fetcher,
            binance: crate::config::Config::default().binance,
            book_balance_range_pct: 5.0,
            daily_reconciliation_settings: daily_settings,
            pipeline_buffer_size: 16,
            shutdown_rx,
        }));

        let connection_manager = Arc::new(ConnectionManager::with_config(
            "wss://example.com",
            "SPOT",
            PRIMARY_SYMBOL,
            ctx.spot_fetcher.clone(),
            ReconnectionConfig::default(),
        ));
        let trade_pipeline = spawn_spot_trade_pipeline(ctx.clone(), connection_manager);

        let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/binance_spot_trade_stream.json");
        let payload = fs::read_to_string(fixture_path).unwrap();
        let messages: Vec<StreamMessage> = serde_json::from_str(&payload).unwrap();

        let mut live_rx = live_tx.subscribe();
        let mut trade_count = 0usize;
        for message in messages {
            if message.stream.ends_with("@trade") {
                trade_pipeline.try_send_raw(message.data).unwrap();
                trade_count += 1;
            }
        }

        let live_msg = tokio::time::timeout(Duration::from_secs(1), live_rx.recv())
            .await
            .expect("timed out waiting for live broadcast")
            .unwrap();
        let live_json: Value = serde_json::from_str(&live_msg).unwrap();
        assert_eq!(live_json["type"], "spot_pressure");
        assert!(!buffer.lock().await.is_empty());

        tokio::time::sleep(Duration::from_millis(50)).await;
        let stored = {
            let guard = storage.lock().await;
            guard.stats().total_trades.load(Ordering::Relaxed)
        };
        assert_eq!(stored, trade_count as u64);

        let trade_stats = ctx.metrics.trade_stats();
        assert!(trade_stats.get("spot").copied().unwrap_or(0) >= trade_count as u64);
    }

    #[tokio::test]
    async fn test_futures_pipeline_recorded_payload_replay() {
        let dir = tempdir().unwrap();
        let storage_settings = StorageSettings {
            buffer_size: 16,
            flush_interval_secs: 1,
            fsync_on_flush: false,
        };
        let storage = DataStorage::new(dir.path(), storage_settings.clone()).unwrap();
        let storage = Arc::new(Mutex::new(storage));
        let futures_storage = Arc::new(Mutex::new(
            DataStorage::new(dir.path().join("futures"), storage_settings.clone()).unwrap(),
        ));
        let book_ticker_storage =
            Arc::new(BookTickerStorage::new(dir.path(), storage_settings).unwrap());

        let metrics = Arc::new(MetricsCollector::new());
        let breaker = Arc::new(CircuitBreaker::new("test"));
        let limiter = Arc::new(RateLimiterManager::new_binance());
        let spot_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Spot,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));
        let futures_fetcher = Arc::new(HistoricalDataFetcher::new(
            MarketKind::Futures,
            breaker.clone(),
            metrics.clone(),
            "https://example.com".to_string(),
        ));

        let builder = Arc::new(Mutex::new(EnhancedCandlestickBuilder::new(60)));
        let buffer = Arc::new(Mutex::new(RollingWeeklyData::new()));
        let latest_spot_price = Arc::new(Mutex::new(0.0));
        let latest_mark_price = Arc::new(Mutex::new(0.0));
        let (live_tx, _) = broadcast::channel(16);
        let (relative_tx, _) = broadcast::channel(16);
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);

        let daily_settings = DailyReconciliationSettings::from_config(&DataManagementConfig {
            enable_daily_reconciliation: false,
            daily_publish_time_utc: "10:00".to_string(),
            publish_grace_minutes: 5,
        });

        let ctx = Arc::new(BinanceContext::new(BinanceContextArgs {
            builder,
            buffer: buffer.clone(),
            latest_spot_price,
            latest_mark_price: latest_mark_price.clone(),
            storage: storage.clone(),
            futures_storage: futures_storage.clone(),
            volume_profile: test_volume_profile(),
            book_ticker_storage,
            live_tx,
            relative_tx,
            metrics,
            api_breaker: breaker,
            rate_limiter: limiter,
            spot_fetcher,
            futures_fetcher,
            binance: crate::config::Config::default().binance,
            book_balance_range_pct: 5.0,
            daily_reconciliation_settings: daily_settings,
            pipeline_buffer_size: 16,
            shutdown_rx,
        }));

        let connection_manager = Arc::new(ConnectionManager::with_config(
            "wss://example.com",
            "FUTURES",
            PRIMARY_SYMBOL,
            ctx.futures_fetcher.clone(),
            ReconnectionConfig::default(),
        ));
        let trade_pipeline = spawn_futures_trade_pipeline(ctx.clone(), connection_manager);
        let book_ticker_tx = spawn_futures_book_ticker_pipeline(ctx.clone());
        let mark_price_tx = spawn_mark_price_pipeline(ctx.clone());
        let open_interest_tx = spawn_open_interest_pipeline(ctx.clone());

        let stream_fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/binance_futures_stream.json");
        let payload = fs::read_to_string(stream_fixture).unwrap();
        let messages: Vec<StreamMessage> = serde_json::from_str(&payload).unwrap();

        let mut trade_count = 0usize;
        for message in messages {
            if message.stream.ends_with("@trade") {
                trade_pipeline.try_send(message.data).unwrap();
                trade_count += 1;
            } else if message.stream.ends_with("@bookTicker") {
                book_ticker_tx.try_send(message.data).unwrap();
            } else if message.stream.ends_with("@markPrice") {
                mark_price_tx.try_send(message.data).unwrap();
            }
        }

        let oi_fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/binance_open_interest_samples.json");
        let oi_payload = fs::read_to_string(oi_fixture).unwrap();
        let oi_samples: Vec<OpenInterestSample> = serde_json::from_str(&oi_payload).unwrap();
        for sample in oi_samples {
            open_interest_tx.send(sample).await.unwrap();
        }

        tokio::time::sleep(Duration::from_millis(100)).await;

        assert_eq!(trade_count, 2);
        let stored_futures = {
            let guard = futures_storage.lock().await;
            guard.stats().total_trades.load(Ordering::Relaxed)
        };
        assert_eq!(stored_futures, trade_count as u64);
        let profile = ctx.volume_profile.lock().await.snapshot();
        assert!(!profile.bins.is_empty());
        assert_eq!(profile.source, "binance_btcusdt_perpetual_trades");
        assert_eq!(profile.coverage, "locally_observed");
        let trade_stats = ctx.metrics.trade_stats();
        assert!(trade_stats.get("futures").copied().unwrap_or(0) >= 1);

        let last_book_ts = ctx.last_futures_book_ticker_ts.load(Ordering::Relaxed);
        assert!(last_book_ts > 0);

        let latest_mark = *latest_mark_price.lock().await;
        assert!((latest_mark - 20000.1).abs() < 1e-6);

        let latest_oi = { ctx.builder.lock().await.get_latest_open_interest() };
        assert!((latest_oi - 12346.0).abs() < 1e-6);
    }
}
