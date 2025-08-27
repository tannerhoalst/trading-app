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

#[derive(Debug, Deserialize)]
struct OpenInterestUpdate {
    #[serde(rename = "oi")]
    open_interest: String,
    #[serde(rename = "E")]
    event_time: Option<u64>,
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

pub async fn set_relative_tx(tx: tokio::sync::broadcast::Sender<String>) {
    let mut relative_tx = RELATIVE_TX.lock().await;
    *relative_tx = Some(tx);
}

/// Broadcasts relative value updates to all connected frontend clients.
/// Called when min/max extremes change, requiring all relative values to be recalculated.
async fn send_relative_updates(buffer: &tokio::sync::MutexGuard<'_, RollingWeeklyData>) {
    use crate::websocket::outbound::RelativeUpdatePayload;
    
    let updates = buffer.get_relative_updates();
    if updates.is_empty() {
        return;
    }
    
    let payload = RelativeUpdatePayload {
        r#type: "relative_update".to_string(),
        updates,
    };
    
    if let Ok(json) = serde_json::to_string(&payload) {
        let relative_tx = RELATIVE_TX.lock().await;
        if let Some(tx) = relative_tx.as_ref() {
            let _ = tx.send(json);
            println!("[RELATIVE] Sent {} relative value updates to frontend", payload.updates.len());
        }
    }
}

async fn fetch_current_open_interest() -> Result<f64, Box<dyn std::error::Error>> {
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
    
    let spot = start_spot_trade_stream();
    let futures = start_futures_trade_and_oi_stream();
    join!(spot, futures);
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
                                send_relative_updates(&buffer).await;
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
    let url = "wss://fstream.binance.com/stream?streams=btcusdt@trade/btcusdt@openInterest";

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

    println!("Connected to Binance FUTURES stream (trades + open interest)");

    // Spawn a background task to broadcast live snapshot updates every 200ms.
    {
        let data = DATA.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(200));
            loop {
                interval.tick().await;
                let spot_price = {
                    let ls = LATEST_SPOT_PRICE.lock().await;
                    *ls
                };
                let builder_lock = BUILDER.lock().await;
                if let Some(mut live_data) = builder_lock.live_total_data() {
                    live_data.candle.spot_close = spot_price;
                    let mut buffer = data.lock().await;
                    buffer.push(live_data.clone());
                    // Removed spam log - this runs 5 times per second
                }
            }
        });
    }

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
                                        
                                        // If relative values were recalculated, send update to frontend
                                        if recalculated {
                                            send_relative_updates(&buffer).await;
                                        }
                                        
                                        println!(
                                            "[PERP TRADE] Pushed new TotalData for current_time={} with {} trades",
                                            total_data.current_time, total_data.tape.number_of_trades
                                        );
                                    }
                                }
                                Err(e) => eprintln!(
                                    "[PERP] Failed to parse trade: {} | Data: {}",
                                    e, data_field
                                ),
                            }
                        }

                        s if s.ends_with("@openInterest") => {
                            match serde_json::from_value::<OpenInterestUpdate>(data_field.clone()) {
                                Ok(oi) => {
                                    // Log first successful open interest message as connection confirmation
                                    static FIRST_OI: std::sync::Once = std::sync::Once::new();
                                    FIRST_OI.call_once(|| {
                                        println!("Connected to Binance OPEN INTEREST stream");
                                    });
                                    let open_interest: f64 = oi.open_interest.parse().unwrap_or(0.0);
                                    let event_time = oi.event_time.unwrap_or_else(|| {
                                        use std::time::{SystemTime, UNIX_EPOCH};
                                        SystemTime::now()
                                            .duration_since(UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_millis() as u64
                                    });
                                    
                                    // Get the previous value for change detection
                                    let prev_oi = {
                                        let builder = BUILDER.lock().await;
                                        builder.get_latest_open_interest()
                                    };
                                    
                                    // Update the builder's tracked open interest
                                    let mut builder = BUILDER.lock().await;
                                    builder.update_open_interest(open_interest);
                                    drop(builder); // Release lock early
                                    
                                    // Update the buffer and trigger recalculation if needed
                                    let mut buffer = DATA.lock().await;
                                    let mut needs_broadcast = false;
                                    
                                    // Update all recent items that don't have finalized OI yet
                                    // (items from current candle period)
                                    if let Some(current_interval) = buffer.data.iter().rev()
                                        .filter_map(|opt| opt.as_ref())
                                        .next()
                                        .map(|item| item.candle_open_time) {
                                        
                                        for item_opt in buffer.data.iter_mut().rev() {
                                            if let Some(item) = item_opt.as_mut() {
                                                if item.candle_open_time == current_interval {
                                                    let old_oi = item.imbalance.open_interest;
                                                    item.imbalance.open_interest = open_interest;
                                                    
                                                    // Recalculate relative OI if it changed significantly
                                                    if (old_oi - open_interest).abs() > 0.001 {
                                                        needs_broadcast = true;
                                                    }
                                                } else {
                                                    break; // Stop at previous candle
                                                }
                                            }
                                        }
                                    }
                                    
                                    // Send updates if OI changed significantly
                                    if needs_broadcast {
                                        send_relative_updates(&buffer).await;
                                    }
                                    
                                    // Enhanced logging with change percentage
                                    let change_pct = if prev_oi != 0.0 {
                                        (open_interest - prev_oi) / prev_oi * 100.0
                                    } else {
                                        0.0
                                    };
                                    
                                    if change_pct.abs() > 0.01 { // Log significant changes
                                        println!(
                                            "[OI] {} → {} BTC ({:+.3}%) at {}",
                                            prev_oi, open_interest, change_pct, event_time
                                        );
                                    }
                                }
                                Err(e) => eprintln!(
                                    "[PERP] Failed to parse open interest: {} | Data: {}",
                                    e, data_field
                                ),
                            }
                        }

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
