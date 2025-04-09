mod math;
mod router;
mod websocket;

use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};

use websocket::binance::{BUILDER, DATA, start_binance_stream};
use websocket::outbound::{AppState, run_ws_server};

#[tokio::main]
async fn main() {
    println!("🚀 Binance HFT backend starting...");

    // Initialize shared broadcast channel
    let (tx, _) = broadcast::channel(100);

    // Shared buffer already lives in `DATA`
    let app_state = AppState {
        buffer: Arc::clone(&DATA),
        tx,
    };

    // Start WebSocket server to push data to frontend
    tokio::spawn(run_ws_server(app_state.clone()));

    // Start Binance data streams
    start_binance_stream().await;
}
