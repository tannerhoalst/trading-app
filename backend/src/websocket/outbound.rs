use axum::{Router, response::IntoResponse, routing::get};
use axum_extra::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use futures::{SinkExt, stream::StreamExt};
use serde_json;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};

use crate::math::rolling_week::RollingWeeklyData;

#[derive(Clone)]
pub struct AppState {
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
}

pub async fn run_ws_server(state: AppState) {
    let app = Router::new().route(
        "/ws",
        get(move |ws: WebSocketUpgrade| handle_ws(ws, state.clone())),
    );

    let addr = SocketAddr::from(([127, 0, 0, 1], 3001));
    println!("WebSocket server running at ws://{}/ws", addr);
    axum::Server::bind(&addr)
        .serve(app.into_make_service())
        .await
        .unwrap();
}

async fn handle_ws(ws: WebSocketUpgrade, state: AppState) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_connection(socket, state))
}

async fn handle_connection(mut socket: WebSocket, state: AppState) {
    let mut rx = state.tx.subscribe();

    // Immediately send the current buffer to the client
    if let Ok(data) = state.buffer.lock().await.get_all().try_into() {
        if let Ok(json) = serde_json::to_string(&data) {
            let _ = socket.send(Message::Text(json)).await;
        }
    }

    // Spawn a task to periodically broadcast data to all clients
    let buffer = state.buffer.clone();
    let tx = state.tx.clone();
    tokio::spawn(async move {
        loop {
            if let Ok(data) = buffer.lock().await.get_all().try_into() {
                if let Ok(json) = serde_json::to_string(&data) {
                    let _ = tx.send(json);
                }
            }
            tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        }
    });

    // Forward broadcast messages to the connected client
    while let Ok(msg) = rx.recv().await {
        if socket.send(Message::Text(msg)).await.is_err() {
            break;
        }
    }
}
