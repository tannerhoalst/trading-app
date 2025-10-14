use chrono::{DateTime, Days, Duration as ChronoDuration, NaiveDate, NaiveTime, TimeZone, Utc};
use futures_util::{SinkExt, StreamExt};
use once_cell::sync::{Lazy, OnceCell};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::convert::{TryFrom, TryInto};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_tungstenite::{tungstenite::protocol::Message, MaybeTlsStream, WebSocketStream};
use tracing::{debug, error, info, warn};

// === Connection Management ===
use super::connection_manager::{current_unix_time, ConnectionManager, ReconnectionConfig};
use super::outbound::WebSocketMessage;

// === MATH MODULES ===
use crate::math::rolling_week::RollingWeeklyData;
use crate::math::trades::{EnhancedCandlestickBuilder, TradeType};
use crate::math::types::TotalData;
use crate::storage::{DataStorage, StoredTrade};

// === Professional Features ===
use crate::circuit_breaker::CircuitBreaker;
use crate::config::DataManagementConfig;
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

#[derive(Debug, Deserialize)]
struct BookTicker {
    #[serde(rename = "b")]
    bid_price: String,
    #[serde(rename = "B")]
    _bid_quantity: String,
    #[serde(rename = "a")]
    ask_price: String,
    #[serde(rename = "A")]
    _ask_quantity: String,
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
pub static BUILDER: Lazy<Mutex<EnhancedCandlestickBuilder>> =
    Lazy::new(|| Mutex::new(EnhancedCandlestickBuilder::new(60)));
pub static DATA: Lazy<Arc<Mutex<RollingWeeklyData>>> =
    Lazy::new(|| Arc::new(Mutex::new(RollingWeeklyData::new())));
pub static LATEST_SPOT_PRICE: Lazy<Mutex<f64>> = Lazy::new(|| Mutex::new(0.0));
static STORAGE: OnceCell<Arc<Mutex<DataStorage>>> = OnceCell::new();
static RELATIVE_TX: Lazy<Mutex<Option<tokio::sync::broadcast::Sender<String>>>> =
    Lazy::new(|| Mutex::new(None));
static LIVE_TX: Lazy<Mutex<Option<tokio::sync::broadcast::Sender<String>>>> =
    Lazy::new(|| Mutex::new(None));
static LAST_DAILY_BACKFILL: Lazy<Mutex<Option<NaiveDate>>> = Lazy::new(|| Mutex::new(None));
static DAILY_BACKFILL_IN_PROGRESS: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));
static DAILY_RECONCILIATION_SETTINGS: OnceCell<DailyReconciliationSettings> = OnceCell::new();
static DAILY_RECONCILIATION_TASK_STARTED: OnceCell<()> = OnceCell::new();

// Professional features - initialized from main
static METRICS: OnceCell<Arc<MetricsCollector>> = OnceCell::new();
static API_BREAKER: OnceCell<Arc<CircuitBreaker>> = OnceCell::new();
static RATE_LIMITER: OnceCell<Arc<RateLimiterManager>> = OnceCell::new();
static HISTORICAL_FETCHER: OnceCell<Arc<HistoricalDataFetcher>> = OnceCell::new();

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

fn metrics() -> Arc<MetricsCollector> {
    METRICS.get().cloned().unwrap_or_else(|| {
        let default = Arc::new(MetricsCollector::new());
        let _ = METRICS.set(default.clone());
        default
    })
}

fn api_breaker() -> Arc<CircuitBreaker> {
    API_BREAKER.get().cloned().unwrap_or_else(|| {
        let default = Arc::new(CircuitBreaker::new("binance_api"));
        let _ = API_BREAKER.set(default.clone());
        default
    })
}

fn rate_limiter() -> Arc<RateLimiterManager> {
    RATE_LIMITER.get().cloned().unwrap_or_else(|| {
        let default = Arc::new(RateLimiterManager::new_binance());
        let _ = RATE_LIMITER.set(default.clone());
        default
    })
}

fn storage() -> Arc<Mutex<DataStorage>> {
    STORAGE.get().cloned().unwrap_or_else(|| {
        let default = Arc::new(Mutex::new(DataStorage::new("trade_data")));
        let _ = STORAGE.set(default.clone());
        default
    })
}

fn historical_fetcher() -> Arc<HistoricalDataFetcher> {
    HISTORICAL_FETCHER.get().cloned().unwrap_or_else(|| {
        let fetcher = Arc::new(HistoricalDataFetcher::new(
            api_breaker(),
            metrics(),
            "https://fapi.binance.com".to_string(),
        ));
        let _ = HISTORICAL_FETCHER.set(fetcher.clone());
        fetcher
    })
}

/// Provide externally constructed dependencies for the Binance streaming layer.
pub fn init_binance_metrics(metrics: Arc<MetricsCollector>) {
    if METRICS.set(metrics).is_err() {
        tracing::warn!("Binance metrics already initialised; ignoring duplicate init");
    }
}

pub fn init_circuit_breaker(breaker: Arc<CircuitBreaker>) {
    if API_BREAKER.set(breaker).is_err() {
        tracing::warn!("Binance circuit breaker already initialised; ignoring duplicate init");
    }
}

pub fn init_rate_limiter(manager: Arc<RateLimiterManager>) {
    if RATE_LIMITER.set(manager).is_err() {
        tracing::warn!("Binance rate limiter already initialised; ignoring duplicate init");
    }
}

pub fn init_storage(storage: Arc<Mutex<DataStorage>>) {
    if STORAGE.set(storage).is_err() {
        tracing::warn!("Binance storage already initialised; ignoring duplicate init");
    }
}

pub fn init_historical_fetcher(fetcher: Arc<HistoricalDataFetcher>) {
    if HISTORICAL_FETCHER.set(fetcher).is_err() {
        tracing::warn!("Binance historical fetcher already initialised; ignoring duplicate init");
    }
}

pub fn init_daily_reconciliation(settings: DailyReconciliationSettings) {
    if DAILY_RECONCILIATION_SETTINGS.set(settings).is_err() {
        tracing::warn!("Daily reconciliation already initialised; ignoring duplicate init");
    }
}

// Rate limiting for broadcasts
static LAST_BROADCAST_TIME: Lazy<Mutex<u64>> = Lazy::new(|| Mutex::new(0));
const MIN_BROADCAST_INTERVAL_MS: u64 = 50;

// Buffer management
const MAX_BUFFER_SIZE: usize = 100000; // Maximum trades in buffer
const BUFFER_CLEANUP_THRESHOLD: usize = 90000; // Trigger cleanup at 90% capacity
const PRIMARY_SYMBOL: &str = "BTCUSDT";

pub async fn set_relative_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut relative_tx = RELATIVE_TX.lock().await;
    *relative_tx = Some(tx);
}

pub async fn set_live_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut live_tx = LIVE_TX.lock().await;
    *live_tx = Some(tx);
}

#[derive(Serialize)]
struct HistoricalSnapshotPayload {
    r#type: String,
    data: Vec<TotalData>,
    count: usize,
}

async fn send_system_event(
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

    if let Ok(json) = serde_json::to_string(&message) {
        let live_tx = LIVE_TX.lock().await;
        if let Some(tx) = live_tx.as_ref() {
            let _ = tx.send(json);
        }
    }
}

async fn broadcast_historical_snapshot() -> Result<()> {
    let snapshot = {
        let buffer = DATA.lock().await;
        buffer.get_deduplicated_candles()
    };

    let count = snapshot.len();
    let payload = HistoricalSnapshotPayload {
        r#type: "historical".to_string(),
        data: snapshot,
        count,
    };

    let json = serde_json::to_string(&payload).map_err(|e| {
        TradingError::SystemError(format!("Failed to serialize historical payload: {}", e))
    })?;

    let live_tx = LIVE_TX.lock().await;
    if let Some(tx) = live_tx.as_ref() {
        let _ = tx.send(json);
    }

    Ok(())
}

/// Check buffer size and handle overflow
async fn check_buffer_overflow(buffer_size: usize) -> Result<()> {
    if buffer_size >= MAX_BUFFER_SIZE {
        metrics().record_ws_error("buffer", "overflow");
        return Err(TradingError::BufferOverflow);
    }

    if buffer_size >= BUFFER_CLEANUP_THRESHOLD {
        warn!(
            "Buffer approaching capacity: {}/{}",
            buffer_size, MAX_BUFFER_SIZE
        );
        // Trigger cleanup in background
        let _ = tokio::spawn(async move {
            let mut buffer = DATA.lock().await;
            let old_size = buffer.len();
            buffer.cleanup_old_data();
            let new_size = buffer.len();
            info!("Buffer cleanup: {} -> {} entries", old_size, new_size);
        });
    }

    Ok(())
}

/// Detect data gaps and trigger backfill if needed
async fn detect_and_fill_gap(last_timestamp: u64, current_timestamp: u64) -> Result<()> {
    if last_timestamp == 0 {
        return Ok(()); // No previous data to compare
    }

    let gap_ms = current_timestamp.saturating_sub(last_timestamp);

    // Ignore very small gaps (< 1 second)
    if gap_ms < 1000 {
        return Ok(());
    }

    // Log significant gaps
    if gap_ms > 60000 {
        // Gap larger than 1 minute
        error!("Large data gap detected: {} ms", gap_ms);
        metrics().record_ws_error("data", "large_gap");

        // For very large gaps, return error
        if gap_ms > 3600000 {
            return Err(TradingError::DataGap(last_timestamp, current_timestamp));
        }
    }

    info!("Filling data gap of {} ms", gap_ms);

    // Use historical fetcher to fill the gap
    match historical_fetcher()
        .fill_gap(PRIMARY_SYMBOL, last_timestamp, current_timestamp)
        .await
    {
        Ok(trades) => {
            info!("Fetched {} trades to fill gap", trades.len());

            for trade in trades {
                let mut builder = BUILDER.lock().await;
                if let Some(total_data) = builder.process_trade(
                    trade.price as f64 / 100.0,
                    trade.quantity as f64 / 100000000.0,
                    !trade.is_buyer_maker,
                    trade.timestamp,
                    TradeType::Spot,
                ) {
                    let mut buffer = DATA.lock().await;
                    check_buffer_overflow(buffer.len()).await?;
                    let _ = buffer.push(total_data);
                } else if let Some(mut current_data) = builder.get_current_candle_data() {
                    let buffer = DATA.lock().await;
                    current_data = buffer.calculate_relative_values(current_data);

                    if current_data.premium.premium > 0.0 {
                        let premium_msg = WebSocketMessage::PremiumUpdate {
                            time: current_data.candle_open_time,
                            value: current_data.premium.premium,
                        };

                        let live_tx = LIVE_TX.lock().await;
                        if let Some(tx) = live_tx.as_ref() {
                            if let Ok(json) = serde_json::to_string(&premium_msg) {
                                let _ = tx.send(json);
                            }
                        }
                    }
                }
            }

            Ok(())
        }
        Err(e) => {
            error!("Failed to fill gap: {}", e);
            metrics().record_ws_error("historical", "gap_fill_failed");
            Err(e)
        }
    }
}

/// Trigger reconciliation of the previous day's historical trades.
async fn trigger_previous_day_reconciliation(symbol: &str) {
    let today = Utc::now().date_naive();
    let Some(previous_day) = today.pred_opt() else {
        return;
    };

    {
        let marker = LAST_DAILY_BACKFILL.lock().await;
        if marker.as_ref() == Some(&previous_day) {
            return;
        }
    }

    {
        let mut in_progress = DAILY_BACKFILL_IN_PROGRESS.lock().await;
        if *in_progress {
            return;
        }
        *in_progress = true;
    }

    let storage = storage();
    let fetcher = historical_fetcher();
    let metrics = metrics();
    let symbol = symbol.to_string();

    let _ = tokio::spawn(async move {
        let day_str = previous_day.format("%Y-%m-%d").to_string();
        send_system_event(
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

                    let _ = process_historical_trades(missing_trades.clone()).await;

                    if let Err(e) = broadcast_historical_snapshot().await {
                        error!("Failed to broadcast historical snapshot: {}", e);
                    }

                    send_system_event(
                        "daily_backfill",
                        "completed",
                        Some(format!("Inserted {} trades for {}", added, day_str)),
                        Some(json!({ "day": day_str, "inserted": added })),
                    )
                    .await;
                } else {
                    send_system_event(
                        "daily_backfill",
                        "completed",
                        Some(format!("No missing trades for {}", day_str)),
                        Some(json!({ "day": day_str, "inserted": 0 })),
                    )
                    .await;
                }

                let mut marker = LAST_DAILY_BACKFILL.lock().await;
                *marker = Some(previous_day);
            }
            Err(e) => {
                error!(
                    "❌ Failed to reconcile previous day {} trades: {}",
                    previous_day, e
                );
                send_system_event(
                    "daily_backfill",
                    "failed",
                    Some(e.to_string()),
                    Some(json!({ "day": day_str })),
                )
                .await;
            }
        }

        let mut in_progress = DAILY_BACKFILL_IN_PROGRESS.lock().await;
        *in_progress = false;
    });
}

fn start_daily_reconciliation_task_if_needed() {
    if let Some(settings) = DAILY_RECONCILIATION_SETTINGS.get() {
        if !settings.enabled {
            return;
        }

        if DAILY_RECONCILIATION_TASK_STARTED.set(()).is_ok() {
            let settings = settings.clone();
            let _ = tokio::spawn(async move {
                run_daily_reconciliation_scheduler(settings).await;
            });
        }
    }
}

async fn run_daily_reconciliation_scheduler(settings: DailyReconciliationSettings) {
    loop {
        let now = Utc::now();
        let next_run = next_scheduled_run(now, &settings);

        let wait_duration = match next_run.signed_duration_since(now).to_std() {
            Ok(duration) => duration,
            Err(_) => Duration::from_secs(0),
        };

        if wait_duration.as_secs() > 0 {
            tokio::time::sleep(wait_duration).await;
        }

        trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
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

/// Fetch Binance's published data for the previous day and persist any missing trades.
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

    {
        let storage_guard = storage.lock().await;
        for trade in &missing_trades {
            storage_guard.add_trade(trade.clone())?;
        }
        storage_guard.flush()?;
    }

    metrics.record_trade("previous_day_backfill", missing_trades.len() as f64);
    Ok(missing_trades)
}

/// Process historical trades retrieved from the API and report the last timestamp applied.
async fn process_historical_trades(trades: Vec<StoredTrade>) -> Option<u64> {
    if trades.is_empty() {
        info!("No historical trades to process");
        return None;
    }

    info!("Processing {} historical trades", trades.len());

    let mut processed = 0usize;
    let mut skipped = 0usize;
    let mut last_timestamp = None;

    for trade in trades {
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

        let mut builder = BUILDER.lock().await;
        if let Some(total_data) = builder.process_trade(
            trade_obj.price,
            trade_obj.quantity,
            !trade_obj.is_buyer_maker,
            trade_obj.timestamp,
            TradeType::Spot,
        ) {
            let mut buffer = DATA.lock().await;

            if let Err(e) = check_buffer_overflow(buffer.len()).await {
                error!("Buffer overflow processing historical trades: {}", e);
                buffer.cleanup_old_data();
            }

            let _ = buffer.push(total_data);
            processed += 1;
        } else if let Some(mut current_data) = builder.get_current_candle_data() {
            let buffer = DATA.lock().await;
            current_data = buffer.calculate_relative_values(current_data);

            if current_data.premium.premium > 0.0 {
                let premium_msg = WebSocketMessage::PremiumUpdate {
                    time: current_data.candle_open_time,
                    value: current_data.premium.premium,
                };

                let live_tx = LIVE_TX.lock().await;
                if let Some(tx) = live_tx.as_ref() {
                    if let Ok(json) = serde_json::to_string(&premium_msg) {
                        let _ = tx.send(json);
                    }
                }
            }
        }
    }

    info!(
        "Processed {} historical trades ({} skipped)",
        processed, skipped
    );

    metrics().record_trade("historical", processed as f64);
    last_timestamp
}

/// Broadcasts complete updates for all indicators when data changes
async fn broadcast_all_updates(total_data: &TotalData) {
    use crate::websocket::outbound::WebSocketMessage;

    let live_tx = LIVE_TX.lock().await;
    if let Some(tx) = live_tx.as_ref() {
        // Send candle update
        let candle_msg = WebSocketMessage::CandleUpdate {
            time: total_data.candle_open_time,
            open: total_data.candle.open,
            high: total_data.candle.high,
            low: total_data.candle.low,
            close: total_data.candle.close,
            volume: total_data.candle.volume,
            tape_speed: total_data.tape.number_of_trades,
        };

        if let Ok(json) = serde_json::to_string(&candle_msg) {
            let _ = tx.send(json);
        }

        // Send premium update only if we have valid premium data
        if total_data.premium.premium > 0.0 {
            let premium_msg = WebSocketMessage::PremiumUpdate {
                time: total_data.candle_open_time,
                value: total_data.premium.premium,
            };

            if let Ok(json) = serde_json::to_string(&premium_msg) {
                let _ = tx.send(json);
            }
        }

        // Send imbalance update
        let imbalance_msg = WebSocketMessage::ImbalanceUpdate {
            time: total_data.candle_open_time,
            value: total_data.imbalance.perp_imbalance,
            perp_delta: total_data.imbalance.perp_volume_delta,
            spot_delta: total_data.imbalance.spot_volume_delta,
        };

        if let Ok(json) = serde_json::to_string(&imbalance_msg) {
            let _ = tx.send(json);
        }

        // Send bands update
        if total_data.bands.vwap != 0.0 {
            let bands_msg = WebSocketMessage::BandsUpdate {
                time: total_data.candle_open_time,
                vwap: total_data.bands.vwap,
                outer_upper: total_data.bands.outer_upper,
                outer_lower: total_data.bands.outer_lower,
                inner_upper: total_data.bands.inner_upper,
                inner_lower: total_data.bands.inner_lower,
            };

            if let Ok(json) = serde_json::to_string(&bands_msg) {
                let _ = tx.send(json);
            }
        }
    }
}

/// Broadcasts an open interest update
async fn broadcast_oi_update(time: u64, value: f64) {
    use crate::websocket::outbound::WebSocketMessage;

    let msg = WebSocketMessage::OpenInterestUpdate { time, value };

    if let Ok(json) = serde_json::to_string(&msg) {
        let live_tx = LIVE_TX.lock().await;
        if let Some(tx) = live_tx.as_ref() {
            let _ = tx.send(json);
        }
    }
}

/// Broadcasts a tape speed update
async fn broadcast_tape_speed_update(time: u64, value: u64) {
    use crate::websocket::outbound::WebSocketMessage;

    let msg = WebSocketMessage::TapeSpeedUpdate { time, value };

    if let Ok(json) = serde_json::to_string(&msg) {
        let live_tx = LIVE_TX.lock().await;
        if let Some(tx) = live_tx.as_ref() {
            let _ = tx.send(json);
        }
    }
}

/// Broadcasts relative value ranges to all connected frontend clients
async fn send_relative_ranges(buffer: &tokio::sync::MutexGuard<'_, RollingWeeklyData>) {
    use crate::websocket::outbound::{
        AbsoluteRange, RangeValues, RelativeRanges, RelativeRangesPayload,
    };

    let ranges = buffer.get_current_ranges();

    let payload = RelativeRangesPayload {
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
            premium: RangeValues {
                min: ranges.premium_min,
                max: ranges.premium_max,
            },
        },
    };

    if let Ok(json) = serde_json::to_string(&payload) {
        let relative_tx = RELATIVE_TX.lock().await;
        if let Some(tx) = relative_tx.as_ref() {
            let _ = tx.send(json);
            debug!("[RELATIVE] Sent min/max ranges to frontend for local calculation");
        }
    }
}

async fn fetch_current_open_interest() -> Result<f64> {
    #[derive(Deserialize)]
    struct OpenInterestResponse {
        #[serde(rename = "openInterest")]
        open_interest: String,
    }

    let url = "https://fapi.binance.com/fapi/v1/openInterest?symbol=BTCUSDT";
    let endpoint = "/fapi/v1/openInterest";

    // Check rate limit first
    rate_limiter().acquire(endpoint).await?;

    // Use circuit breaker for API calls
    api_breaker()
        .call(|| async {
            let timer = PerfTimer::new("binance_api_open_interest");
            let start = Instant::now();

            let client = reqwest::Client::new();
            let response = client
                .get(url)
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let status = response.status().as_u16();
            let duration_ms = start.elapsed().as_millis() as f64;

            // Record metrics
            metrics().record_api_request(endpoint, "GET", duration_ms, status);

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

/// Enhanced main entry point with robust reconnection and data continuity
pub async fn start_binance_stream() {
    info!("🚀 Starting enhanced Binance stream with data integrity checks");
    start_daily_reconciliation_task_if_needed();

    // Step 1: Check stored data integrity and find gaps
    let mut last_stored_timestamp = 0u64;
    {
        let storage_handle = storage();
        let storage = storage_handle.lock().await;

        // Load recent data to check for gaps
        let trades = storage.load_today_data().unwrap_or_else(|_| Vec::new());

        if !trades.is_empty() {
            // Find the last timestamp
            if let Some(last_trade) = trades.last() {
                last_stored_timestamp = last_trade.timestamp;
                info!("📊 Last stored trade timestamp: {}", last_stored_timestamp);
            }

            // Check for gaps in stored data
            let mut prev_timestamp = 0u64;
            let mut gaps_found = 0;

            for trade in &trades {
                if prev_timestamp > 0 {
                    let gap = trade.timestamp.saturating_sub(prev_timestamp);
                    if gap > 60000 {
                        // Gap larger than 1 minute
                        warn!(
                            "Found gap in stored data: {} ms at timestamp {}",
                            gap, trade.timestamp
                        );
                        gaps_found += 1;
                    }
                }
                prev_timestamp = trade.timestamp;
            }

            if gaps_found > 0 {
                warn!("⚠️ Found {} gaps in stored data", gaps_found);
                metrics().record_ws_error("startup", "data_gaps_found");
            }

            info!("🔄 Replaying {} trades from stored data", trades.len());
            drop(storage);

            // Process stored trades with buffer overflow checks
            for trade in trades {
                let mut builder = BUILDER.lock().await;
                if let Some(total_data) = builder.process_trade(
                    trade.price as f64 / 100.0,
                    trade.quantity as f64 / 100000000.0,
                    !trade.is_buyer_maker,
                    trade.timestamp,
                    TradeType::Spot,
                ) {
                    let mut buffer = DATA.lock().await;

                    // Check buffer overflow
                    if let Err(e) = check_buffer_overflow(buffer.len()).await {
                        error!("Buffer overflow during startup: {}", e);
                        buffer.cleanup_old_data();
                    }

                    let _ = buffer.push(total_data);
                }
            }

            info!("✅ Historical data loaded into buffer");
        } else {
            info!("📭 No stored data found, starting fresh");
        }
    }

    // Step 2: Check for gap between stored data and current time
    if last_stored_timestamp > 0 {
        let current_time = current_unix_time();
        let gap_ms = current_time.saturating_sub(last_stored_timestamp);

        if gap_ms > 60000 {
            // Gap larger than 1 minute
            warn!(
                "Gap detected between stored data and current time: {} ms",
                gap_ms
            );

            // Backfill the gap
            info!(
                "🔄 Backfilling gap from {} to {}",
                last_stored_timestamp, current_time
            );

            match detect_and_fill_gap(last_stored_timestamp, current_time).await {
                Ok(()) => info!("✅ Gap successfully filled"),
                Err(e) => error!("❌ Failed to fill gap: {}", e),
            }
        }
    }

    // Step 3: Fetch initial open interest with rate limiting
    {
        match fetch_current_open_interest().await {
            Ok(oi) => {
                info!("📊 Initial open interest: {} BTC", oi);
                let mut builder = BUILDER.lock().await;
                builder.update_open_interest(oi);

                // Update metrics
                metrics().update_business_metrics(0.0, oi, 0.0, 0.0);
            }
            Err(e) => {
                warn!("⚠️ Failed to fetch initial open interest: {}", e);

                // If rate limited, wait before continuing
                if matches!(e, TradingError::RateLimitExceeded { .. }) {
                    warn!("Rate limited on startup, waiting 60 seconds");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            }
        }
    }

    // Start enhanced streams with connection management
    let spot = start_enhanced_spot_stream();
    let futures = start_enhanced_futures_stream();
    tokio::join!(spot, futures);
}

/// Enhanced spot stream with connection management
async fn start_enhanced_spot_stream() {
    // Subscribe to both trade and book ticker streams for complete data
    let url = "wss://stream.binance.com:9443/stream?streams=btcusdt@trade/btcusdt@bookTicker";

    // Create custom reconnection config for spot
    let mut config = ReconnectionConfig::default();
    config.initial_delay_ms = 500;
    config.max_delay_ms = 30000;
    config.reset_after_seconds = 600; // Reset counter after 10 minutes of stability

    let connection_manager = ConnectionManager::with_config(url, "SPOT", PRIMARY_SYMBOL, config);
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;

    loop {
        let (ws_stream, reused_stream) = match pending_stream.take() {
            Some(stream) => (stream, true),
            None => match connection_manager.connect().await {
                Ok(stream) => (stream, false),
                Err(e) => {
                    error!("[SPOT] Failed to connect: {}", e);
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                if let Some(last_ts) =
                                    process_historical_trades(outcome.gap_trades).await
                                {
                                    connection_manager.update_last_trade(last_ts).await;
                                }
                            }
                            pending_stream = Some(outcome.stream);
                            info!("[SPOT] Reconnection successful");
                            trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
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
        metrics().set_connection_count(1.0);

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
                            if let Some(last_ts) = process_historical_trades(trades).await {
                                connection_manager.update_last_trade(last_ts).await;
                            }
                        }
                        Err(e) => {
                            error!("[SPOT] Failed to fill gap: {}", e);
                        }
                    }
                }
            }

            trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
        }

        // Set up health monitoring
        let health_check_interval = tokio::time::interval(Duration::from_secs(60));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                // Handle incoming messages
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            // Record WebSocket message metric
                            metrics().record_ws_message("spot");

                            // Parse the stream message to determine event type
                            if let Ok(stream_msg) = serde_json::from_str::<StreamMessage>(&text) {
                                if stream_msg.stream.contains("@trade") {
                                    // Handle trade event
                                    if let Ok(raw_trade) = serde_json::from_value::<SpotTrade>(stream_msg.data) {
                                        let trade = match Trade::try_from(raw_trade) {
                                            Ok(trade) => trade,
                                            Err(err) => {
                                                warn!("[SPOT] Invalid trade payload: {}", err);
                                                metrics().record_ws_error("spot", "invalid_trade_parse");
                                                continue;
                                            }
                                        };
                                        let timer = PerfTimer::new("spot_trade_processing");

                                        // Validate trade data
                                        if !trade.is_valid() {
                                            warn!("[SPOT] Invalid trade data received");
                                            metrics().record_ws_error("spot", "invalid_trade_data");
                                            continue;
                                        }

                                        // Log trade details for debugging
                                        trade.log_details("SPOT");

                                        // Check for data gaps
                                        {
                                            let state = connection_manager.get_state().await;
                                            if state.last_trade_timestamp > 0 {
                                                let gap = trade.timestamp.saturating_sub(state.last_trade_timestamp);
                                                if gap > 10000 { // Gap larger than 10 seconds
                                                    warn!("[SPOT] Gap detected: {} ms", gap);

                                                    // Try to fill the gap in background
                                                    let last_ts = state.last_trade_timestamp;
                                                    let current_ts = trade.timestamp;
                                                    let _ = tokio::spawn(async move {
                                                        if let Err(e) = detect_and_fill_gap(last_ts, current_ts).await {
                                                            error!("Failed to fill gap: {}", e);
                                                        }
                                                    });
                                                }
                                            }
                                        }

                                        // Update connection manager's last timestamp
                                        connection_manager.update_last_trade(trade.timestamp).await;

                                        // Store trade to disk
                                        {
                                            let storage_handle = storage();
                                            let storage = storage_handle.lock().await;
                                            // Convert to integer format for storage
                                            let stored_trade = StoredTrade::new(
                                                (trade.price * 100.0) as u64,  // 2 decimal places
                                                (trade.quantity * 100000000.0) as u64,  // 8 decimal places
                                                trade.is_buyer_maker,
                                                trade.timestamp,
                                            );
                                            if let Err(e) = storage.add_trade(stored_trade) {
                                                error!("Failed to store trade: {}", e);
                                            }
                                        }

                                        // Update latest spot price
                                        {
                                            let mut latest = LATEST_SPOT_PRICE.lock().await;
                                            *latest = trade.price;
                                        }

                                        // Process trade
                                        let mut builder = BUILDER.lock().await;
                                        let mut buffer = DATA.lock().await;

                                        // Check buffer overflow before processing
                                        if let Err(e) = check_buffer_overflow(buffer.len()).await {
                                            error!("[SPOT] Buffer overflow: {}", e);
                                            buffer.cleanup_old_data();
                                        }

                                        if let Some(mut total_data) = builder.process_trade(
                                            trade.price,
                                            trade.quantity,
                                            !trade.is_buyer_maker,
                                            trade.timestamp,
                                            TradeType::Spot,
                                        ) {
                                            total_data.candle.spot_close = trade.price;
                                            let recalculated = buffer.push(total_data.clone());

                                            if recalculated {
                                                send_relative_ranges(&buffer).await;
                                            }

                                            debug!(
                                                "[SPOT] Pushed new TotalData for current_time={} with spot_close={}",
                                                total_data.current_time, total_data.candle.spot_close
                                            );
                                        } else {
                                            // Spot trade updated existing candle, broadcast premium update
                                            // Get current candle data which includes updated spot price
                                            if let Some(mut current_data) = builder.get_current_candle_data() {
                                                current_data = buffer.calculate_relative_values(current_data);

                                                // Only send premium update if we have valid premium data
                                                if current_data.premium.premium > 0.0 {
                                                    let premium_msg = WebSocketMessage::PremiumUpdate {
                                                        time: current_data.candle_open_time,
                                                        value: current_data.premium.premium,
                                                    };

                                                    let live_tx = LIVE_TX.lock().await;
                                                    if let Some(tx) = live_tx.as_ref() {
                                                        if let Ok(json) = serde_json::to_string(&premium_msg) {
                                                            let _ = tx.send(json);
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Record trade processing metrics
                                        metrics().record_trade("spot", timer.elapsed_micros() as f64);
                                    }
                                } else if stream_msg.stream.contains("@bookTicker") {
                                    // Handle book ticker event for bid/ask prices
                                    if let Ok(book_ticker) = serde_json::from_value::<BookTicker>(stream_msg.data) {
                                        let bid = book_ticker.bid_price.parse::<f64>().unwrap_or(0.0);
                                        let ask = book_ticker.ask_price.parse::<f64>().unwrap_or(0.0);

                                        // Update the builder with order book data
                                        let mut builder = BUILDER.lock().await;
                                        builder.update_order_book(bid, ask);

                                        debug!("[SPOT] Updated order book: bid={:.2}, ask={:.2}", bid, ask);
                                    }
                                }
                            } else {
                                metrics().record_ws_error("spot", "invalid_stream_format");
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            metrics().record_ws_message("spot_ping");
                            if let Err(e) = write.send(Message::Pong(payload)).await {
                                error!("Error sending SPOT pong: {}", e);
                                metrics().record_ws_error("spot", "pong_failed");
                                break;
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            warn!("SPOT stream closed: {:?}", frame);
                            metrics().record_ws_error("spot", "connection_closed");
                            break;
                        }
                        Some(Err(e)) => {
                            error!("WebSocket error on SPOT stream: {}", e);
                            metrics().record_ws_error("spot", &e.to_string());
                            break;
                        }
                        None => {
                            warn!("SPOT stream ended");
                            metrics().record_ws_error("spot", "stream_ended");
                            break;
                        }
                        _ => {}
                    }
                }

                // Periodic health check
                _ = health_check_interval.tick() => {
                    debug!("[SPOT] Performing health check");
                    // The connection is implicitly healthy if we're still receiving messages
                    let state = connection_manager.get_state().await;
                    debug!("[SPOT] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        warn!("[SPOT] Disconnected from Binance stream");
        metrics().set_connection_count(0.0);

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    if let Some(last_ts) = process_historical_trades(outcome.gap_trades).await {
                        connection_manager.update_last_trade(last_ts).await;
                    }
                }
                pending_stream = Some(outcome.stream);
                info!("[SPOT] Reconnection successful");
                trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
            }
            Err(e) => {
                error!("[SPOT] Reconnection failed: {}", e);
                pending_stream = None;
            }
        }
    }
}

/// Enhanced futures stream with connection management
async fn start_enhanced_futures_stream() {
    use serde_json::Value;

    // Subscribe to trade, book ticker, and mark price streams for complete data
    let url = "wss://fstream.binance.com/stream?streams=btcusdt@trade/btcusdt@bookTicker/btcusdt@markPrice";

    // Create custom reconnection config for futures
    let mut config = ReconnectionConfig::default();
    config.initial_delay_ms = 500;
    config.max_delay_ms = 30000;
    config.reset_after_seconds = 600;

    let connection_manager = ConnectionManager::with_config(url, "FUTURES", PRIMARY_SYMBOL, config);
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;

    // Spawn background task for open interest updates
    {
        let _ = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            loop {
                let _ = interval.tick().await;
                match fetch_current_open_interest().await {
                    Ok(oi) => {
                        let prev_oi = {
                            let builder = BUILDER.lock().await;
                            builder.get_latest_open_interest()
                        };

                        if (oi - prev_oi).abs() > 0.001 {
                            {
                                let mut builder = BUILDER.lock().await;
                                builder.update_open_interest(oi);
                            }

                            let current_time = {
                                let mut buffer = DATA.lock().await;
                                let now = current_unix_time();
                                // Convert to seconds for candle alignment (60-second candles)
                                let current_candle_start = (now / 1000 / 60) * 60;

                                for item_opt in buffer.data.iter_mut().rev() {
                                    if let Some(item) = item_opt.as_mut() {
                                        if item.candle_open_time == current_candle_start {
                                            item.imbalance.open_interest = oi;
                                        } else {
                                            break;
                                        }
                                    }
                                }

                                send_relative_ranges(&buffer).await;
                                current_candle_start * 1000 // Convert back to milliseconds for broadcast
                            };

                            broadcast_oi_update(current_time, oi).await;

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
                        error!("[OI API] Failed to fetch open interest: {}", e);
                    }
                }
            }
        });
    }

    loop {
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
                            trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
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
        metrics().set_connection_count(2.0); // Both spot and futures connected
        trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;

        let health_check_interval = tokio::time::interval(Duration::from_secs(60));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                        msg = read.next() => {
                            match msg {
                                Some(Ok(Message::Text(text))) => {
                                    metrics().record_ws_message("futures");

                                    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                        let stream_type = parsed["stream"].as_str().unwrap_or("");
                                        let data_field = &parsed["data"];

                                        if stream_type.ends_with("@trade") {
                                            if let Ok(raw_trade) = serde_json::from_value::<PerpTrade>(data_field.clone()) {
                                                let trade = match Trade::try_from(raw_trade) {
                                                    Ok(trade) => trade,
                                                    Err(err) => {
                                                        warn!("[FUTURES] Invalid trade payload: {}", err);
                                                        metrics().record_ws_error("futures", "invalid_trade_parse");
                                                        continue;
                                                    }
                                                };
                                                let timer = PerfTimer::new("futures_trade_processing");

                                                // Update connection manager's last timestamp
                                                connection_manager.update_last_trade(trade.timestamp).await;

                                                let mut builder = BUILDER.lock().await;
                                                let mut buffer = DATA.lock().await;

                                                if let Some(mut total_data) = builder.process_trade(
                                                    trade.price,
                                                    trade.quantity,
                                                    !trade.is_buyer_maker,
                                                    trade.timestamp,
                                                    TradeType::Perp,
                                                ) {
                                                    let spot_price = {
                                                        let ls = LATEST_SPOT_PRICE.lock().await;
                                                        *ls
                                                    };
                                                    total_data.candle.spot_close = spot_price;
                                                    let recalculated = buffer.push(total_data.clone());

                                                    broadcast_all_updates(&total_data).await;

                                                    if recalculated {
                                                        send_relative_ranges(&buffer).await;
                                                    }

                                                    debug!(
                                                        "[PERP TRADE] Pushed new TotalData for current_time={} with {} trades",
                                                        total_data.current_time, total_data.tape.number_of_trades
                                                    );

                                                    // Update business metrics
                                                    metrics().update_business_metrics(
                                                        total_data.candle.close,
                                                        total_data.imbalance.open_interest,
                                                        total_data.spot_pressure.value,
                                                        total_data.imbalance.perp_imbalance,
                                                    );
                                                } else {
                                                    // Always send immediate tape speed update (not rate limited)
                                                    if let Some(current_data) = builder.get_current_candle_data() {
                                                        info!(
                                                            "[FUTURES] Sending tape speed update: time={}, count={}, candle_close={}",
                                                            current_data.candle_open_time,
                                                            current_data.tape.number_of_trades,
                                                            current_data.candle.close
                                                        );
                                                        broadcast_tape_speed_update(
                                                            current_data.candle_open_time,
                                                            current_data.tape.number_of_trades
                                                        ).await;
                                                    } else {
                                                        warn!("[FUTURES] No current candle data available for tape speed update");
                                                    }

                                                    // Broadcast in-progress candle with rate limiting
                                                    let now = current_unix_time();
                                                    let mut last_broadcast = LAST_BROADCAST_TIME.lock().await;

                                                    if now - *last_broadcast >= MIN_BROADCAST_INTERVAL_MS {
                                                        *last_broadcast = now;

                                                        if let Some(mut current_data) = builder.get_current_candle_data() {
                                                            current_data = buffer.calculate_relative_values(current_data);
                                                            broadcast_all_updates(&current_data).await;
                                                        }
                                                    }
                                                }

                                                // Record trade processing metrics
                                                metrics().record_trade("futures", timer.elapsed_micros() as f64);
                                            } else {
                                                metrics().record_ws_error("futures", "invalid_trade_format");
                                            }
                                        } else if stream_type.ends_with("@bookTicker") {
                                            // Handle futures book ticker for better price discovery
                                            if let Ok(book_ticker) = serde_json::from_value::<BookTicker>(data_field.clone()) {
                                                let bid = book_ticker.bid_price.parse::<f64>().unwrap_or(0.0);
                                                let ask = book_ticker.ask_price.parse::<f64>().unwrap_or(0.0);

                                                // Note: We could track futures bid/ask separately if needed
                                                debug!("[FUTURES] Book ticker: bid={:.2}, ask={:.2}", bid, ask);
                                            }
                                        } else if stream_type.ends_with("@markPrice") {
                                            // Handle mark price updates if needed for funding rate calculations
                                            debug!("[FUTURES] Mark price update received");
                                        }
                                    } else {
                                        metrics().record_ws_error("futures", "invalid_json");
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    metrics().record_ws_message("futures_ping");
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        error!("Error sending FUTURES pong: {}", e);
                                        metrics().record_ws_error("futures", "pong_failed");
                                        break;
                                    }
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    warn!("FUTURES stream closed: {:?}", frame);
                                    metrics().record_ws_error("futures", "connection_closed");
                                    break;
                                }
                                Some(Err(e)) => {
                                    error!("WebSocket error on FUTURES stream: {}", e);
                                    metrics().record_ws_error("futures", &e.to_string());
                                    break;
                                }
                                None => {
                                    warn!("FUTURES stream ended");
                                    metrics().record_ws_error("futures", "stream_ended");
                                    break;
                                }
                                _ => {}
                            }
                        }

                _ = health_check_interval.tick() => {
                    debug!("[FUTURES] Performing health check");
                    let state = connection_manager.get_state().await;
                    debug!("[FUTURES] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        warn!("[FUTURES] Disconnected from Binance stream");
        metrics().set_connection_count(1.0); // Only spot connected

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
                trigger_previous_day_reconciliation(PRIMARY_SYMBOL).await;
            }
            Err(e) => {
                error!("[FUTURES] Reconnection failed: {}", e);
                pending_stream = None;
                // Continue loop to retry
            }
        }
    }
}
