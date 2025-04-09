use crate::math::rolling_week::RollingWeeklyData;
use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::IntoResponse,
    routing::get,
};
use futures::StreamExt;
use serde_json;
use std::time::Duration;
use std::{net::SocketAddr, sync::Arc};
use tokio::sync::{Mutex, broadcast};
use tracing::{error, info};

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
            // Lock the buffer and get the latest update using our new helper.
            let latest_data_opt = {
                let buf = state_for_broadcast.buffer.lock().await;
                buf.get_latest()
            };
            if let Some(latest_data) = latest_data_opt {
                match serde_json::to_string(&latest_data) {
                    Ok(json) => {
                        let _ = state_for_broadcast.tx.send(json);
                    }
                    Err(e) => error!("Error serializing data: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    // Build the router with the State extractor.
    let app = Router::new().route("/ws", get(handle_ws)).with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], 3001));
    info!("WebSocket server running at ws://{addr}/ws");

    // Bind a TcpListener and start the server.
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app.into_make_service())
        .await
        .unwrap();
}

async fn handle_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_connection(socket, state))
}

async fn handle_connection(mut socket: WebSocket, state: AppState) {
    // Subscribe to the broadcast channel.
    let mut rx = state.tx.subscribe();

    // Get the latest update from the buffer.
    let initial_data_opt = {
        let buf = state.buffer.lock().await;
        buf.get_latest()
    };

    if let Some(data) = initial_data_opt {
        if let Ok(json) = serde_json::to_string(&data) {
            if let Err(e) = socket.send(Message::Text(json.into())).await {
                error!("Failed to send initial data: {e}");
            }
        }
    }

    // Listen for broadcast and client messages.
    loop {
        tokio::select! {
            result = rx.recv() => {
                match result {
                    Ok(msg) => {
                        if let Err(e) = socket.send(Message::Text(msg.into())).await {
                            error!("Failed to send broadcast message: {e}");
                            break;
                        }
                    },
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        error!("Missed {n} messages");
                    },
                    Err(e) => {
                        error!("Broadcast receive error: {e}");
                        break;
                    }
                }
            },
            maybe_msg = socket.next() => {
                match maybe_msg {
                    Some(Ok(Message::Close(_))) | None => {
                        info!("Client disconnected");
                        break;
                    },
                    Some(Ok(_)) => { /* Ignore non-close messages */ },
                    Some(Err(e)) => {
                        error!("WebSocket error: {e}");
                        break;
                    }
                }
            }
        }
    }
}
