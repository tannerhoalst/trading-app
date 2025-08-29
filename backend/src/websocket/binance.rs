use futures_util::{SinkExt, StreamExt};
use once_cell::sync::Lazy;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::join;
use tokio::sync::Mutex;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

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

// OpenInterestUpdate struct removed - now using REST API polling for open interest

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
// These static variables maintain the global application state.
// BUILDER: Constructs 60-second candles from individual trades
// DATA: Circular buffer holding 1 week of minute-by-minute data
// LATEST_SPOT_PRICE: Most recent spot price for premium calculations
// STORAGE: Handles persistent storage to JSONL files
// RELATIVE_TX: Broadcast channel for sending relative updates when extremes change
pub static BUILDER: Lazy<Mutex<CandlestickBuilder>> =
    Lazy::new(|| Mutex::new(CandlestickBuilder::new(60))); //60 sec candle time (candle_time)
pub static DATA: Lazy<Arc<Mutex<RollingWeeklyData>>> =
    Lazy::new(|| Arc::new(Mutex::new(RollingWeeklyData::new())));
pub static LATEST_SPOT_PRICE: Lazy<Mutex<f64>> = Lazy::new(|| Mutex::new(0.0));
pub static STORAGE: Lazy<Mutex<DataStorage>> = 
    Lazy::new(|| Mutex::new(DataStorage::new("trade_data")));
static RELATIVE_TX: Lazy<tokio::sync::Mutex<Option<tokio::sync::broadcast::Sender<String>>>> = 
    Lazy::new(|| tokio::sync::Mutex::new(None));
    
static LIVE_TX: Lazy<tokio::sync::Mutex<Option<tokio::sync::broadcast::Sender<String>>>> = 
    Lazy::new(|| tokio::sync::Mutex::new(None));

// Rate limiting for broadcasts (to prevent overwhelming frontend)
static LAST_BROADCAST_TIME: Lazy<Mutex<u64>> = Lazy::new(|| Mutex::new(0));
const MIN_BROADCAST_INTERVAL_MS: u64 = 50; // Max 20 updates per second

pub async fn set_relative_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut relative_tx = RELATIVE_TX.lock().await;
    *relative_tx = Some(tx);
}

pub async fn set_live_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut live_tx = LIVE_TX.lock().await;
    *live_tx = Some(tx);
}

/// Helper function to get the current Unix timestamp (in milliseconds)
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
        
        // Send bands update (only on candle completion when bands are calculated)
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
        
        // OI is sent separately via broadcast_oi_update when it changes
    }
}

/// Broadcasts an open interest update
async fn broadcast_oi_update(time: u64, value: f64) {
    use crate::websocket::outbound::WebSocketMessage;
    
    let msg = WebSocketMessage::OpenInterestUpdate {
        time,
        value,
    };
    
    if let Ok(json) = serde_json::to_string(&msg) {
        let live_tx = LIVE_TX.lock().await;
        if let Some(tx) = live_tx.as_ref() {
            let _ = tx.send(json);
        }
    }
}

/// Broadcasts relative value ranges to all connected frontend clients.
/// Called when min/max extremes change, allowing frontend to recalculate relative values locally.
async fn send_relative_ranges(buffer: &tokio::sync::MutexGuard<'_, RollingWeeklyData>) {
    use crate::websocket::outbound::{RelativeRangesPayload, RelativeRanges, RangeValues, AbsoluteRange};
    
    // Get the current min/max values from the buffer's segment trees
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
            println!("[RELATIVE] Sent min/max ranges to frontend for local calculation");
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
    let response = client.get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await?;
    
    let data: OpenInterestResponse = response.json().await?;
    let oi = data.open_interest.parse::<f64>().unwrap_or(0.0);
    Ok(oi)
}

/// Main entry point for Binance data collection.
/// 
/// # Startup Sequence
/// 1. Fetches current open interest from REST API
/// 2. Loads last 24 hours of stored trades from disk
/// 3. Replays historical trades to rebuild candles
/// 4. Connects to Binance WebSocket streams (spot & futures)
/// 5. Processes live trades and broadcasts to frontend
/// 
/// # Data Processing
/// - Spot trades: Update price and volume, stored to disk
/// - Futures trades: Update perp metrics and tape speed
/// - Open interest: Updated via separate WebSocket stream
/// - Live snapshots: Broadcast every 200ms during active candle
/// - Completed candles: Trigger relative value recalculation if extremes change
pub async fn start_binance_stream() {
    // Fetch current open interest before processing historical data
    {
        match fetch_current_open_interest().await {
            Ok(oi) => {
                println!("📊 Initial open interest: {} BTC", oi);
                println!("📊 This value will be updated via WebSocket stream");
                let mut builder = BUILDER.lock().await;
                builder.update_open_interest(oi);
            }
            Err(e) => {
                println!("⚠️ Failed to fetch initial open interest: {}", e);
                println!("⚠️ Open interest will be populated from WebSocket stream");
            }
        }
    }
    
    // Load recent data on startup (24 hours to ensure we have enough candles)
    {
        let storage = STORAGE.lock().await;
        // Try to load last 24 hours, fallback to today only if that fails
        let trades = match storage.load_recent_data(24) {
            Ok(trades) if !trades.is_empty() => trades,
            _ => storage.load_today_data().unwrap_or_else(|_| Vec::new())
        };
        
        if !trades.is_empty() {
            println!("🔄 Replaying {} trades from stored data", trades.len());
            drop(storage); // Release lock before processing
            
            // Process trades in batches to build candles
            for trade in trades {
                // Feed historical trades into the builder
                let mut builder = BUILDER.lock().await;
                if let Some(total_data) = builder.process_trade(
                    trade.price,
                    trade.quantity,
                    !trade.is_buyer_maker,  // is_buy is opposite of is_buyer_maker
                    trade.timestamp,
                    TradeType::Spot
                ) {
                    // Push completed candles to the buffer
                    let mut buffer = DATA.lock().await;
                    buffer.push(total_data);
                }
            }
            
            println!("✅ Historical data loaded into buffer");
        }
    }
    
    // Start both streams with automatic reconnection
    let spot = start_spot_trade_stream_with_reconnect();
    let futures = start_futures_trade_stream_with_reconnect(); 
    let oi_poller = poll_open_interest();
    join!(spot, futures, oi_poller);
}

async fn start_spot_trade_stream_with_reconnect() {
    let mut reconnect_attempts = 0;
    let max_reconnect_delay = 60_000; // Max 60 seconds
    
    loop {
        println!("[SPOT] Starting trade stream (attempt #{})", reconnect_attempts + 1);
        start_spot_trade_stream().await;
        
        // Stream disconnected, implement exponential backoff
        reconnect_attempts += 1;
        let delay = std::cmp::min(1000 * (2_u64.pow(reconnect_attempts.min(10))), max_reconnect_delay);
        println!("[SPOT] ⚠️ Stream disconnected. Reconnecting in {}ms...", delay);
        
        // Reset attempts after successful long connection (>5 minutes)
        if reconnect_attempts > 0 {
            tokio::select! {
                _ = tokio::time::sleep(tokio::time::Duration::from_millis(delay)) => {},
            }
        }
    }
}

async fn start_futures_trade_stream_with_reconnect() {
    let mut reconnect_attempts = 0;
    let max_reconnect_delay = 60_000; // Max 60 seconds
    
    loop {
        println!("[FUTURES] Starting trade stream (attempt #{})", reconnect_attempts + 1);
        start_futures_trade_and_oi_stream().await;
        
        // Stream disconnected, implement exponential backoff
        reconnect_attempts += 1;
        let delay = std::cmp::min(1000 * (2_u64.pow(reconnect_attempts.min(10))), max_reconnect_delay);
        println!("[FUTURES] ⚠️ Stream disconnected. Reconnecting in {}ms...", delay);
        
        // Reset attempts after successful long connection (>5 minutes)
        if reconnect_attempts > 0 {
            tokio::select! {
                _ = tokio::time::sleep(tokio::time::Duration::from_millis(delay)) => {},
            }
        }
    }
}

async fn start_spot_trade_stream() {
    let url = "wss://stream.binance.com:9443/ws/btcusdt@trade";

    {
        // Debug block
        use tokio::net::lookup_host;
        use url::Url;
        let parsed_url = Url::parse(url).expect("Failed to parse URL for debugging");
        if let Some(host) = parsed_url.host_str() {
            let port = parsed_url.port_or_known_default().unwrap_or(443);
            println!("[DEBUG] Attempting to resolve host: {}:{}", host, port);
            match lookup_host((host, port)).await {
                Ok(mut addresses) => {
                    if let Some(address) = addresses.next() {
                        println!("[DEBUG] Resolved IP address: {}", address.ip());
                    } else {
                        println!("[DEBUG] No IP address found for host.");
                    }
                }
                Err(e) => {
                    println!("[DEBUG] DNS lookup failed: {}", e);
                }
            }
        }
    }

    let (ws_stream, _) = match connect_async(url).await {
        Ok(stream) => stream,
        Err(e) => {
            eprintln!("Failed to connect to Binance SPOT stream: {}", e);
            eprintln!("If you're using a proxy, please ensure it's configured correctly and that DNS resolution is also proxied.");
            return;
        }
    };
    println!("Connected to Binance SPOT trade stream");

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<SpotTrade>(&text) {
                    Ok(raw_trade) => {
                        let trade: Trade = raw_trade.into();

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
                                eprintln!("Failed to store trade: {}", e);
                            }
                        }

                        {
                            // Update latest spot price.
                            let mut latest = LATEST_SPOT_PRICE.lock().await;
                            *latest = trade.price;
                        }
                        let mut builder = BUILDER.lock().await;
                        let mut buffer = DATA.lock().await;

                        if let Some(mut total_data) = builder.process_trade(
                            trade.price,
                            trade.quantity,
                            !trade.is_buyer_maker,
                            trade.timestamp,
                            TradeType::Spot,
                        ) {
                            // Update the spot close.
                            total_data.candle.spot_close = trade.price;
                            let recalculated = buffer.push(total_data.clone());
                            
                            // If relative values were recalculated, send update to frontend
                            if recalculated {
                                send_relative_ranges(&buffer).await;
                            }
                            
                            // Log using current_time field
                            println!(
                                "[SPOT] Pushed new TotalData for current_time={} with spot_close={}",
                                total_data.current_time, total_data.candle.spot_close
                            );
                        }
                    }
                    Err(_) => println!("[SPOT] Raw: {}", text),
                }
            }

            Ok(Message::Ping(payload)) => {
                if let Err(e) = write.send(Message::Pong(payload)).await {
                    eprintln!("Error sending SPOT pong: {}", e);
                    break;
                }
            }

            Ok(Message::Close(frame)) => {
                println!("SPOT stream closed: {:?}", frame);
                break;
            }

            Ok(_) => {}

            Err(e) => {
                eprintln!("WebSocket error on SPOT stream: {}", e);
                break;
            }
        }
    }

    println!("Disconnected from Binance SPOT stream.");
}

async fn start_futures_trade_and_oi_stream() {
    use serde_json::Value;
    // Note: Binance futures uses "btcusdt" (lowercase) for the stream names
    // The open interest stream updates every 3 seconds
    let url = "wss://fstream.binance.com/stream?streams=btcusdt@trade";

    {
        // Debug block
        use tokio::net::lookup_host;
        use url::Url;
        let parsed_url = Url::parse(url).expect("Failed to parse URL for debugging");
        if let Some(host) = parsed_url.host_str() {
            let port = parsed_url.port_or_known_default().unwrap_or(443);
            println!("[DEBUG] Attempting to resolve host: {}:{}", host, port);
            match lookup_host((host, port)).await {
                Ok(mut addresses) => {
                    if let Some(address) = addresses.next() {
                        println!("[DEBUG] Resolved IP address: {}", address.ip());
                    } else {
                        println!("[DEBUG] No IP address found for host.");
                    }
                }
                Err(e) => {
                    println!("[DEBUG] DNS lookup failed: {}", e);
                }
            }
        }
    }

    let (ws_stream, _) = match connect_async(url).await {
        Ok(stream) => stream,
        Err(e) => {
            eprintln!("Failed to connect to Binance FUTURES stream: {}", e);
            eprintln!("If you're using a proxy, please ensure it's configured correctly and that DNS resolution is also proxied.");
            return;
        }
    };

    println!("Connected to Binance FUTURES stream (trades)");

    // Spawn a background task to fetch open interest from REST API every 5 seconds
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
                        
                        // Only update if value has changed
                        if (oi - prev_oi).abs() > 0.001 {
                            {
                                let mut builder = BUILDER.lock().await;
                                builder.update_open_interest(oi);
                            }
                            
                            // Update the buffer with new OI value
                            let current_time = {
                                let mut buffer = DATA.lock().await;
                                
                                // Update all items in current candle period
                                let current_interval = if let Some(current_interval) = buffer.data.iter().rev()
                                    .filter_map(|opt| opt.as_ref())
                                    .next()
                                    .map(|item| item.candle_open_time) {
                                    
                                    for item_opt in buffer.data.iter_mut().rev() {
                                        if let Some(item) = item_opt.as_mut() {
                                            if item.candle_open_time == current_interval {
                                                item.imbalance.open_interest = oi;
                                            } else {
                                                break;
                                            }
                                        }
                                    }
                                    current_interval
                                } else {
                                    current_unix_time()
                                };
                                
                                // Get relative OI value after update
                                let relative_oi = buffer.data.iter().rev()
                                    .filter_map(|opt| opt.as_ref())
                                    .next()
                                    .map(|item| item.imbalance.relative_open_interest)
                                    .unwrap_or(50.0);
                                    
                                // Send relative updates if needed
                                send_relative_ranges(&buffer).await;
                                
                                (current_interval, relative_oi)
                            };
                            
                            // Broadcast OI update immediately
                            broadcast_oi_update(current_time.0, oi).await;
                            
                            // Log the update
                            let change_pct = if prev_oi != 0.0 {
                                (oi - prev_oi) / prev_oi * 100.0
                            } else {
                                0.0
                            };
                            
                            println!(
                                "[OI API] {} → {} BTC ({:+.3}%)",
                                prev_oi, oi, change_pct
                            );
                        }
                    }
                    Err(e) => {
                        // Log error but continue - don't crash the stream
                        eprintln!("[OI API] Failed to fetch open interest: {}", e);
                    }
                }
            }
        });
    }

    // Removed 200ms timer - trades already trigger updates with proper relative values

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(text)) => match serde_json::from_str::<Value>(&text) {
                Ok(parsed) => {
                    let stream_type = parsed["stream"].as_str().unwrap_or("");
                    let data_field = &parsed["data"];
                    match stream_type {
                        s if s.ends_with("@trade") => {
                            match serde_json::from_value::<PerpTrade>(data_field.clone()) {
                                Ok(raw_trade) => {
                                    let trade: Trade = raw_trade.into();
                                    // Update builder state with the new trade.
                                    let mut builder = BUILDER.lock().await;
                                    let mut buffer = DATA.lock().await;
                                    
                                    if let Some(mut total_data) = builder.process_trade(
                                        trade.price,
                                        trade.quantity,
                                        !trade.is_buyer_maker,
                                        trade.timestamp,
                                        TradeType::Perp,
                                    ) {
                                        // Get latest spot price and update the data
                                        let spot_price = {
                                            let ls = LATEST_SPOT_PRICE.lock().await;
                                            *ls
                                        };
                                        total_data.candle.spot_close = spot_price;
                                        let recalculated = buffer.push(total_data.clone());
                                        
                                        // Immediately broadcast all updates for completed candle
                                        broadcast_all_updates(&total_data).await;
                                        
                                        // If relative values were recalculated, send update to frontend
                                        if recalculated {
                                            send_relative_ranges(&buffer).await;
                                        }
                                        
                                        println!(
                                            "[PERP TRADE] Pushed new TotalData for current_time={} with {} trades",
                                            total_data.current_time, total_data.tape.number_of_trades
                                        );
                                    } else {
                                        // Trade updated current candle - broadcast with rate limiting
                                        let now = current_unix_time();
                                        let mut last_broadcast = LAST_BROADCAST_TIME.lock().await;
                                        
                                        // Only broadcast if enough time has passed
                                        if now - *last_broadcast >= MIN_BROADCAST_INTERVAL_MS {
                                            *last_broadcast = now;
                                            
                                            // Get the current in-progress candle from builder, not buffer!
                                            if let Some(mut current_data) = builder.get_current_candle_data() {
                                                // Calculate relative values using buffer's min/max
                                                current_data = buffer.calculate_relative_values(current_data);
                                                
                                                use crate::websocket::outbound::WebSocketMessage;
                                                
                                                // Only send candle update for in-progress trades (raw values only)
                                                let msg = WebSocketMessage::CandleUpdate {
                                                    time: current_data.candle_open_time,
                                                    open: current_data.candle.open,
                                                    high: current_data.candle.high,
                                                    low: current_data.candle.low,
                                                    close: current_data.candle.close,
                                                    volume: current_data.candle.volume,
                                                    tape_speed: current_data.tape.number_of_trades,
                                                };
                                                
                                                if let Ok(json) = serde_json::to_string(&msg) {
                                                    let live_tx = LIVE_TX.lock().await;
                                                    if let Some(tx) = live_tx.as_ref() {
                                                        let _ = tx.send(json);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(e) => eprintln!(
                                    "[PERP] Failed to parse trade: {} | Data: {}",
                                    e, data_field
                                ),
                            }
                        }

                        // Removed @openInterest handler - now using REST API polling

                        _ => {
                            println!("[PERP] Unknown stream type: {}", stream_type);
                        }
                    }
                }
                Err(e) => eprintln!("[PERP] Failed to parse combined stream JSON: {}", e),
            },

            Ok(Message::Ping(payload)) => {
                if let Err(e) = write.send(Message::Pong(payload)).await {
                    eprintln!("Error sending FUTURES pong: {}", e);
                    break;
                }
            }

            Ok(Message::Close(frame)) => {
                println!("FUTURES stream closed: {:?}", frame);
                break;
            }

            Ok(_) => {}

            Err(e) => {
                eprintln!("WebSocket error on FUTURES stream: {}", e);
                break;
            }
        }
    }

    println!("Disconnected from Binance FUTURES stream.");
}
