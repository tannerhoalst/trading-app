use futures_util::{SinkExt, StreamExt};
use once_cell::sync::Lazy;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::{debug, error, info, warn};

// === Connection Management ===
use super::connection_manager::{ConnectionManager, ReconnectionConfig};

// === MATH MODULES ===
use crate::math::rolling_week::RollingWeeklyData;
use crate::math::trades::{CandlestickBuilder, TradeType};
use crate::math::types::TotalData;
use crate::storage::{DataStorage, StoredTrade};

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

#[derive(Debug)]
struct Trade {
    price: f64,
    quantity: f64,
    is_buyer_maker: bool,
    timestamp: u64,
}

impl From<SpotTrade> for Trade {
    fn from(st: SpotTrade) -> Self {
        Self {
            price: st.price.parse().unwrap_or(0.0),
            quantity: st.quantity.parse().unwrap_or(0.0),
            is_buyer_maker: st.is_buyer_maker,
            timestamp: st.trade_time,
        }
    }
}

impl From<PerpTrade> for Trade {
    fn from(pt: PerpTrade) -> Self {
        Self {
            price: pt.price.parse().unwrap_or(0.0),
            quantity: pt.quantity.parse().unwrap_or(0.0),
            is_buyer_maker: pt.is_buyer_maker,
            timestamp: pt.trade_time,
        }
    }
}

// === Shared State ===
pub static BUILDER: Lazy<Mutex<CandlestickBuilder>> =
    Lazy::new(|| Mutex::new(CandlestickBuilder::new(60)));
pub static DATA: Lazy<Arc<Mutex<RollingWeeklyData>>> =
    Lazy::new(|| Arc::new(Mutex::new(RollingWeeklyData::new())));
pub static LATEST_SPOT_PRICE: Lazy<Mutex<f64>> = Lazy::new(|| Mutex::new(0.0));
pub static STORAGE: Lazy<Mutex<DataStorage>> =
    Lazy::new(|| Mutex::new(DataStorage::new("trade_data")));
static RELATIVE_TX: Lazy<tokio::sync::Mutex<Option<tokio::sync::broadcast::Sender<String>>>> =
    Lazy::new(|| tokio::sync::Mutex::new(None));
static LIVE_TX: Lazy<tokio::sync::Mutex<Option<tokio::sync::broadcast::Sender<String>>>> =
    Lazy::new(|| tokio::sync::Mutex::new(None));

// Rate limiting for broadcasts
static LAST_BROADCAST_TIME: Lazy<Mutex<u64>> = Lazy::new(|| Mutex::new(0));
const MIN_BROADCAST_INTERVAL_MS: u64 = 50;

pub async fn set_relative_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut relative_tx = RELATIVE_TX.lock().await;
    *relative_tx = Some(tx);
}

pub async fn set_live_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut live_tx = LIVE_TX.lock().await;
    *live_tx = Some(tx);
}

/// Process a batch of historical trades
async fn process_historical_trades(trades: Vec<StoredTrade>) {
    info!("Processing {} historical trades", trades.len());

    for trade in trades {
        // Process the trade through the builder
        let mut builder = BUILDER.lock().await;
        if let Some(total_data) = builder.process_trade(
            trade.price,
            trade.quantity,
            !trade.is_buyer_maker,
            trade.timestamp,
            TradeType::Spot,
        ) {
            // Push completed candles to the buffer
            let mut buffer = DATA.lock().await;
            buffer.push(total_data);
        }
    }

    info!("Historical trades processed successfully");
}

/// Helper function to get current Unix timestamp in milliseconds
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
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

        // Send premium update
        let premium_msg = WebSocketMessage::PremiumUpdate {
            time: total_data.candle_open_time,
            value: total_data.premium.premium,
        };

        if let Ok(json) = serde_json::to_string(&premium_msg) {
            let _ = tx.send(json);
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

async fn fetch_current_open_interest() -> Result<f64, Box<dyn std::error::Error + Send + Sync>> {
    #[derive(Deserialize)]
    struct OpenInterestResponse {
        #[serde(rename = "openInterest")]
        open_interest: String,
    }

    let url = "https://fapi.binance.com/fapi/v1/openInterest?symbol=BTCUSDT";
    let client = reqwest::Client::new();
    let response = client
        .get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await?;

    let data: OpenInterestResponse = response.json().await?;
    let oi = data.open_interest.parse::<f64>().unwrap_or(0.0);
    Ok(oi)
}

/// Enhanced main entry point with robust reconnection and data continuity
pub async fn start_binance_stream() {
    // Fetch initial open interest
    {
        match fetch_current_open_interest().await {
            Ok(oi) => {
                info!("📊 Initial open interest: {} BTC", oi);
                let mut builder = BUILDER.lock().await;
                builder.update_open_interest(oi);
            }
            Err(e) => {
                warn!("⚠️ Failed to fetch initial open interest: {}", e);
            }
        }
    }

    // Load recent data on startup
    {
        let storage = STORAGE.lock().await;
        let trades = match storage.load_recent_data(24) {
            Ok(trades) if !trades.is_empty() => trades,
            _ => storage.load_today_data().unwrap_or_else(|_| Vec::new()),
        };

        if !trades.is_empty() {
            info!("🔄 Replaying {} trades from stored data", trades.len());
            drop(storage);

            for trade in trades {
                let mut builder = BUILDER.lock().await;
                if let Some(total_data) = builder.process_trade(
                    trade.price,
                    trade.quantity,
                    !trade.is_buyer_maker,
                    trade.timestamp,
                    TradeType::Spot,
                ) {
                    let mut buffer = DATA.lock().await;
                    buffer.push(total_data);
                }
            }

            info!("✅ Historical data loaded into buffer");
        }
    }

    // Start enhanced streams with connection management
    let spot = start_enhanced_spot_stream();
    let futures = start_enhanced_futures_stream();
    tokio::join!(spot, futures);
}

/// Enhanced spot stream with connection management
async fn start_enhanced_spot_stream() {
    let url = "wss://stream.binance.com:9443/ws/btcusdt@trade";

    // Create custom reconnection config for spot
    let mut config = ReconnectionConfig::default();
    config.initial_delay_ms = 500;
    config.max_delay_ms = 30000;
    config.reset_after_seconds = 600; // Reset counter after 10 minutes of stability

    let connection_manager = ConnectionManager::with_config(url, "SPOT", "BTCUSDT", config);

    loop {
        match connection_manager.connect().await {
            Ok(ws_stream) => {
                info!("[SPOT] Connected to Binance trade stream");

                // Check for gap and fill if needed
                let state = connection_manager.get_state().await;
                if state.last_trade_timestamp > 0 {
                    let current_time = current_unix_time();
                    let gap = current_time.saturating_sub(state.last_trade_timestamp);

                    if gap > 5000 {
                        info!(
                            "[SPOT] Detected gap of {} ms, filling with historical data",
                            gap
                        );
                        match connection_manager
                            .fill_gap(state.last_trade_timestamp, current_time)
                            .await
                        {
                            Ok(trades) => {
                                process_historical_trades(trades).await;
                            }
                            Err(e) => {
                                error!("[SPOT] Failed to fill gap: {}", e);
                            }
                        }
                    }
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
                                    if let Ok(raw_trade) = serde_json::from_str::<SpotTrade>(&text) {
                                        let trade: Trade = raw_trade.into();

                                        // Update connection manager's last timestamp
                                        connection_manager.update_last_trade(trade.timestamp).await;

                                        // Store trade to disk
                                        {
                                            let mut storage = STORAGE.lock().await;
                                            let stored_trade = StoredTrade::new(
                                                trade.price,
                                                trade.quantity,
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
                                        }
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        error!("Error sending SPOT pong: {}", e);
                                        break;
                                    }
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    warn!("SPOT stream closed: {:?}", frame);
                                    break;
                                }
                                Some(Err(e)) => {
                                    error!("WebSocket error on SPOT stream: {}", e);
                                    break;
                                }
                                None => {
                                    warn!("SPOT stream ended");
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
            }
            Err(e) => {
                error!("[SPOT] Failed to connect: {}", e);
            }
        }

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    info!(
                        "[SPOT] Ignoring {} gap trades returned during reconnection",
                        outcome.gap_trades.len()
                    );
                }
                info!("[SPOT] Reconnection successful");
            }
            Err(e) => {
                error!("[SPOT] Reconnection failed: {}", e);
                // Continue loop to retry
            }
        }
    }
}

/// Enhanced futures stream with connection management
async fn start_enhanced_futures_stream() {
    use serde_json::Value;

    let url = "wss://fstream.binance.com/stream?streams=btcusdt@trade";

    // Create custom reconnection config for futures
    let mut config = ReconnectionConfig::default();
    config.initial_delay_ms = 500;
    config.max_delay_ms = 30000;
    config.reset_after_seconds = 600;

    let connection_manager = ConnectionManager::with_config(url, "FUTURES", "BTCUSDT", config);

    // Spawn background task for open interest updates
    {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            loop {
                interval.tick().await;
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
                                let current_candle_start = (now / 60) * 60;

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
                                current_candle_start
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
        match connection_manager.connect().await {
            Ok(ws_stream) => {
                info!("[FUTURES] Connected to Binance stream");

                // Check for gap and fill if needed (futures trades are less critical)
                let state = connection_manager.get_state().await;
                if state.last_trade_timestamp > 0 {
                    let current_time = current_unix_time();
                    let gap = current_time.saturating_sub(state.last_trade_timestamp);

                    if gap > 10000 {
                        info!(
                            "[FUTURES] Gap detected but skipping fill (futures data less critical)"
                        );
                    }
                }

                let health_check_interval = tokio::time::interval(Duration::from_secs(60));
                tokio::pin!(health_check_interval);

                let (mut write, mut read) = ws_stream.split();

                loop {
                    tokio::select! {
                        msg = read.next() => {
                            match msg {
                                Some(Ok(Message::Text(text))) => {
                                    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                        let stream_type = parsed["stream"].as_str().unwrap_or("");
                                        let data_field = &parsed["data"];

                                        if stream_type.ends_with("@trade") {
                                            if let Ok(raw_trade) = serde_json::from_value::<PerpTrade>(data_field.clone()) {
                                                let trade: Trade = raw_trade.into();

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
                                                } else {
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
                                            }
                                        }
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        error!("Error sending FUTURES pong: {}", e);
                                        break;
                                    }
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    warn!("FUTURES stream closed: {:?}", frame);
                                    break;
                                }
                                Some(Err(e)) => {
                                    error!("WebSocket error on FUTURES stream: {}", e);
                                    break;
                                }
                                None => {
                                    warn!("FUTURES stream ended");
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
            }
            Err(e) => {
                error!("[FUTURES] Failed to connect: {}", e);
            }
        }

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    info!(
                        "[FUTURES] Ignoring {} gap trades returned during reconnection",
                        outcome.gap_trades.len()
                    );
                }
                info!("[FUTURES] Reconnection successful");
            }
            Err(e) => {
                error!("[FUTURES] Reconnection failed: {}", e);
                // Continue loop to retry
            }
        }
    }
}
