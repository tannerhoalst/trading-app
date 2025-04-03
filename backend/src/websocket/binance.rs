use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

pub async fn start_binance_stream() {
    let url = "wss://stream.binance.com:9443/ws/btcusdt@trade";

    let (ws_stream, _) = connect_async(url)
        .await
        .expect("Failed to connect to Binance WebSocket");

    println!("🌐 Connected to Binance raw trade stream");

    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(Message::Text(payload)) => {
                let text = payload.to_string();
                match serde_json::from_str::<Value>(&text) {
                    Ok(json) => println!("📈 Raw trade data: {}", json),
                    Err(e) => eprintln!("❌ Failed to parse JSON: {}", e),
                }
            }

            Ok(Message::Ping(payload)) => {
                println!("📡 Received ping, sending pong");
                if let Err(e) = write.send(Message::Pong(payload)).await {
                    eprintln!("⚠️ Error sending pong: {}", e);
                    break;
                }
            }

            Ok(Message::Close(frame)) => {
                println!("❌ Connection closed: {:?}", frame);
                break;
            }

            Ok(_) => {}

            Err(e) => {
                eprintln!("💥 WebSocket error: {}", e);
                break;
            }
        }
    }

    println!("🔁 Disconnected from Binance stream.");
}
