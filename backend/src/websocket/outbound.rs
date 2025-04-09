use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::IntoResponse,
    routing::get,
};

use crate::math::rolling_week::RollingWeeklyData;
use futures::StreamExt;
use serde_json;
use std::{net::SocketAddr, sync::Arc};
use tokio::sync::{Mutex, broadcast};
use tracing::{error, info};

#[derive(Clone)]
pub struct AppState {
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
}

pub async fn run_ws_server(state: AppState) {
    // Spawn a background task to broadcast updates every second.
    let state_for_broadcast = state.clone();
    tokio::spawn(async move {
        loop {
            // Lock the buffer and clone the owned data from get_all.
            let data: Vec<_> = {
                let buf = state_for_broadcast.buffer.lock().await;
                buf.get_all().iter().map(|d| (*d).clone()).collect()
            };

            // Serialize the owned data to JSON.
            match serde_json::to_string(&data) {
                Ok(json) => {
                    let _ = state_for_broadcast.tx.send(json);
                }
                Err(e) => error!("Error serializing data: {e}"),
            }
            tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        }
    });

    // Build the router using the State extractor.
    let app = Router::new().route("/ws", get(handle_ws)).with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], 3001));
    info!("WebSocket server running at ws://{addr}/ws");

    // Bind a TcpListener to addr.
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();

    // Start the server using axum::serve.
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

    // Collect initial data from the buffer by cloning its owned values.
    let initial_data: Vec<_> = {
        let buf = state.buffer.lock().await;
        buf.get_all().iter().map(|d| (*d).clone()).collect()
    };

    // Serialize and send the initial data. Convert the String into Utf8Bytes via .into()
    if let Ok(json) = serde_json::to_string(&initial_data) {
        if let Err(e) = socket.send(Message::Text(json.into())).await {
            error!("Failed to send initial data: {e}");
        }
    }

    // Enter a loop that simultaneously listens for broadcast messages and incoming socket messages.
    loop {
        tokio::select! {
            // Listen for messages from the broadcast channel.
            result = rx.recv() => {
                match result {
                    Ok(msg) => {
                        // Convert msg (a String) into Utf8Bytes by calling .into() before sending.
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
            // Listen for client messages.
            maybe_msg = socket.next() => {
                match maybe_msg {
                    Some(Ok(Message::Close(_))) | None => {
                        info!("Client disconnected");
                        break;
                    },
                    Some(Ok(_)) => { /* Ignore other messages */ },
                    Some(Err(e)) => {
                        error!("WebSocket error: {e}");
                        break;
                    }
                }
            }
        }
    }
}
