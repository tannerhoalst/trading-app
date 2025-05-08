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

// === Types ===
#[derive(Debug, Deserialize)]
struct SpotTrade {
    e: String,
    E: u64,
    s: String,
    t: u64,
    p: String,
    q: String,
    m: bool,
    M: bool,
    T: u64,
}

#[derive(Debug, Deserialize)]
struct PerpTrade {
    e: String,
    E: u64,
    s: String,
    t: u64,
    p: String,
    q: String,
    m: bool,
    T: u64,
}

#[derive(Debug, Deserialize)]
struct OpenInterestUpdate {
    e: String,
    E: u64,
    s: String,
    oi: String,
}

#[derive(Debug)]
struct Trade {
    symbol: String,
    price: f64,
    quantity: f64,
    is_buyer_maker: bool,
    timestamp: u64,
}

impl From<SpotTrade> for Trade {
    fn from(st: SpotTrade) -> Self {
        Self {
            symbol: st.s,
            price: st.p.parse().unwrap_or(0.0),
            quantity: st.q.parse().unwrap_or(0.0),
            is_buyer_maker: st.m,
            timestamp: st.T,
        }
    }
}

impl From<PerpTrade> for Trade {
    fn from(pt: PerpTrade) -> Self {
        Self {
            symbol: pt.s,
            price: pt.p.parse().unwrap_or(0.0),
            quantity: pt.q.parse().unwrap_or(0.0),
            is_buyer_maker: pt.m,
            timestamp: pt.T,
        }
    }
}

// === Shared State ===
pub static BUILDER: Lazy<Mutex<CandlestickBuilder>> =
    Lazy::new(|| Mutex::new(CandlestickBuilder::new(60))); //60 sec candle time (candle_time)
pub static DATA: Lazy<Arc<Mutex<RollingWeeklyData>>> =
    Lazy::new(|| Arc::new(Mutex::new(RollingWeeklyData::new())));
pub static LATEST_SPOT_PRICE: Lazy<Mutex<f64>> = Lazy::new(|| Mutex::new(0.0));

pub async fn start_binance_stream() {
    let spot = start_spot_trade_stream();
    let futures = start_futures_trade_and_oi_stream();
    join!(spot, futures);
}

async fn start_spot_trade_stream() {
    let url = "wss://stream.binance.com:9443/ws/btcusdt@trade";
    let (ws_stream, _) = connect_async(url)
        .await
        .expect("Failed to connect to Binance SPOT stream");
    println!("Connected to Binance SPOT trade stream");

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<SpotTrade>(&text) {
                    Ok(raw_trade) => {
                        let trade: Trade = raw_trade.into();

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
                            buffer.push(total_data.clone());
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
    let (ws_stream, _) = connect_async(url)
        .await
        .expect("Failed to connect to Binance FUTURES stream");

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
                let mut builder_lock = BUILDER.lock().await;
                if let Some(mut live_data) = builder_lock.live_total_data() {
                    live_data.candle.spot_close = spot_price;
                    let mut buffer = data.lock().await;
                    buffer.push(live_data.clone());
                    println!(
                        "[PERP] Broadcast live update for current_time={} with spot_close={}",
                        live_data.current_time, live_data.candle.spot_close
                    );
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
                                    let _ = builder.process_trade(
                                        trade.price,
                                        trade.quantity,
                                        !trade.is_buyer_maker,
                                        trade.timestamp,
                                        TradeType::Perp,
                                    );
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
                                    let open_interest: f64 = oi.oi.parse().unwrap_or(0.0);
                                    let mut buffer = DATA.lock().await;
                                    if let Some(Some(last)) = buffer.data.iter_mut().rev().next() {
                                        last.imbalance.open_interest = open_interest;
                                        println!(
                                            "[PERP] Updated open interest: {} at current_time={}",
                                            open_interest, last.current_time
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
