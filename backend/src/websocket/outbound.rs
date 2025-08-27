use crate::math::rolling_week::RollingWeeklyData;
use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::IntoResponse,
    routing::get,
};
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};
use tracing::{error, info};

/// A view model that bundles the raw TotalData without pixel mapping.
#[derive(Debug, Serialize)]
pub struct FrontendPayload {
    pub total_data: crate::math::types::TotalData,
}

#[derive(Clone)]
pub struct AppState {
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
}

pub async fn run_ws_server(state: AppState) {
    // Spawn a background task to broadcast the latest update every 20ms.
    let state_for_broadcast = state.clone();
    tokio::spawn(async move {
        loop {
            let latest_data_opt = {
                let buf = state_for_broadcast.buffer.lock().await;
                buf.get_latest()
            };

            if let Some(latest_data) = latest_data_opt {
                // BUILD & BROADCAST
                let payload = FrontendPayload {
                    total_data: latest_data,
                };

                match serde_json::to_string(&payload) {
                    Ok(json) => {
                        let _ = state_for_broadcast.tx.send(json);
                    }
                    Err(e) => error!("Error serializing payload: {}", e),
                }
            }

            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    let app = Router::new()
        .route("/ws", get(handle_ws))
        .merge(crate::router::create_api_router())
        .with_state(state);

    // Listen on all interfaces for network access
    let addr = SocketAddr::from(([0, 0, 0, 0], 3001));
    info!("WebSocket server running at ws://{addr}/ws");
    info!("REST API available at http://{addr}/api/");

    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app.into_make_service())
        .await
        .unwrap();
}

async fn handle_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_connection(socket, state))
}

async fn handle_connection(mut socket: WebSocket, state: AppState) {
    let mut rx = state.tx.subscribe();

    // Send deduplicated historical candles first
    {
        let buf = state.buffer.lock().await;
        
        // Debug: Check buffer state
        println!("Buffer stats: size={}, len={}", buf.data.len(), buf.len);
        let all_data = buf.get_all_data();
        println!("Total data points in buffer: {}", all_data.len());
        
        let historical_data = buf.get_deduplicated_candles();
        
        info!("Sending {} unique candles to new client (from {} total points)", 
              historical_data.len(), all_data.len());
        
        // Create a special message type to indicate historical data batch
        #[derive(Debug, Serialize)]
        struct HistoricalPayload {
            r#type: String,
            data: Vec<crate::math::types::TotalData>,
            count: usize,
        }
        
        let historical_payload = HistoricalPayload {
            r#type: "historical".to_string(),
            data: historical_data.clone(),
            count: historical_data.len(),
        };
        
        if let Ok(json) = serde_json::to_string(&historical_payload) {
            if let Err(e) = socket.send(Message::Text(json.into())).await {
                error!("Failed to send historical data: {}", e);
            }
        }
    }

    // Then forward every broadcast (live data)
    while let Ok(msg) = rx.recv().await {
        if socket.send(Message::Text(msg.into())).await.is_err() {
            info!("Client disconnected");
            break;
        }
    }
}
