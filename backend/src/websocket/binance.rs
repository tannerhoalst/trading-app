use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

use crate::engine::math;

#[derive(Debug, Deserialize)]
struct BinanceTrade {
    e: String, // event type
    E: u64,    // event time
    s: String, // symbol
    t: u64,    // trade ID
    p: String, // price
    q: String, // quantity
    m: bool,   // is buyer the market maker?
    M: bool,   // ignore
    T: u64,    // trade time
}

#[derive(Debug)]
struct Trade {
    symbol: String,
    price: f64,
    quantity: f64,
    is_buyer_maker: bool,
    timestamp: u64,
}

impl From<BinanceTrade> for Trade {
    fn from(bt: BinanceTrade) -> Self {
        Self {
            symbol: bt.s,
            price: bt.p.parse().unwrap_or(0.0),
            quantity: bt.q.parse().unwrap_or(0.0),
            is_buyer_maker: bt.m,
            timestamp: bt.T,
        }
    }
}

pub async fn start_binance_stream() {
    let url = "wss://stream.binance.com:9443/ws/btcusdt@trade";

    let (ws_stream, _) = connect_async(url)
        .await
        .expect("Failed to connect to Binance WebSocket");

    println!("Connected to Binance raw trade stream");

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(payload)) => {
                let text = payload.to_string();

                // Try parsing into struct
                match serde_json::from_str::<BinanceTrade>(&text) {
                    Ok(raw_trade) => {
                        let trade: Trade = raw_trade.into();
                        println!("Parsed trade: {:?}", trade);

                        // Send trade into candle builder
                        let is_buy = !trade.is_buyer_maker; // buyer_maker = true means SELL
                        math::process_trade(trade.price, trade.quantity, is_buy, trade.timestamp);
                    }
                    Err(_) => {
                        // fallback: print raw JSON if it doesn’t match the expected format
                        match serde_json::from_str::<Value>(&text) {
                            Ok(json) => println!("Raw trade data (unparsed): {}", json),
                            Err(e) => eprintln!("Failed to parse JSON: {}", e),
                        }
                    }
                }
            }

            Ok(Message::Ping(payload)) => {
                println!("Received ping, sending pong");
                if let Err(e) = write.send(Message::Pong(payload)).await {
                    eprintln!("Error sending pong: {}", e);
                    break;
                }
            }

            Ok(Message::Close(frame)) => {
                println!("Connection closed: {:?}", frame);
                break;
            }

            Ok(_) => {}

            Err(e) => {
                eprintln!("WebSocket error: {}", e);
                break;
            }
        }
    }

    println!("Disconnected from Binance stream.");
}
