mod engine;
mod router;
mod types;
mod websocket;

#[tokio::main]
async fn main() {
    println!("🚀 Binance HFT backend starting...");

    tokio::spawn(async {
        websocket::binance::start_binance_stream().await;
    });

    websocket::inbound::start().await;
}
