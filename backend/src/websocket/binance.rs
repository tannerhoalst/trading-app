use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::join;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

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
    e: String,  // Event type
    E: u64,     // Event time
    s: String,  // Symbol
    oi: String, // Open interest (string float)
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
            Ok(Message::Text(text)) => match serde_json::from_str::<SpotTrade>(&text) {
                Ok(raw_trade) => {
                    let trade: Trade = raw_trade.into();
                    println!("[SPOT] Trade: {:?}", trade);
                }
                Err(_) => println!("[SPOT] Raw: {}", text),
            },

            Ok(Message::Ping(payload)) => {
                println!("Received ping from SPOT stream, sending pong");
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
    use futures_util::{SinkExt, StreamExt};
    use serde_json::Value;
    use tokio_tungstenite::tungstenite::protocol::Message;

    let url = "wss://fstream.binance.com/stream?streams=btcusdt@trade/btcusdt@openInterest";
    let (ws_stream, _) = connect_async(url)
        .await
        .expect("Failed to connect to Binance FUTURES stream");

    println!("Connected to Binance FUTURES stream (trades + open interest)");

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(text)) => {
                // Combined stream format: {"stream": "...", "data": { ... }}
                match serde_json::from_str::<Value>(&text) {
                    Ok(parsed) => {
                        let stream_type = parsed["stream"].as_str().unwrap_or("");
                        let data = &parsed["data"];

                        match stream_type {
                            s if s.ends_with("@trade") => {
                                match serde_json::from_value::<PerpTrade>(data.clone()) {
                                    Ok(raw_trade) => {
                                        let trade: Trade = raw_trade.into();
                                        println!("[PERP] Trade: {:?}", trade);
                                    }
                                    Err(e) => eprintln!(
                                        "[PERP] Failed to parse trade: {} | Data: {}",
                                        e, data
                                    ),
                                }
                            }

                            s if s.ends_with("@openInterest") => {
                                match serde_json::from_value::<OpenInterestUpdate>(data.clone()) {
                                    Ok(oi) => {
                                        let open_interest: f64 = oi.oi.parse().unwrap_or(0.0);
                                        println!(
                                            "[PERP] Open Interest for {}: {}",
                                            oi.s, open_interest
                                        );
                                    }
                                    Err(e) => eprintln!(
                                        "[PERP] Failed to parse open interest: {} | Data: {}",
                                        e, data
                                    ),
                                }
                            }

                            _ => {
                                println!("[PERP] Unknown stream type: {}", stream_type);
                            }
                        }
                    }
                    Err(e) => eprintln!("[PERP] Failed to parse combined stream JSON: {}", e),
                }
            }

            Ok(Message::Ping(payload)) => {
                println!("Received ping from FUTURES stream, sending pong");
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
