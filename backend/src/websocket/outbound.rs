// src/websocket/outbound.rs

use crate::math::rolling_week::RollingWeeklyData;
use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::IntoResponse,
    routing::get,
};
use futures::StreamExt;
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};
use tracing::{error, info};

/// A helper struct for pixel mapping of the candle in the price panel.
#[derive(Debug, Serialize)]
pub struct PriceMapping {
    pub open_y: f64,
    pub high_y: f64,
    pub low_y: f64,
    pub close_y: f64,
    pub spot_close_y: f64,
}

/// A view model that bundles the raw TotalData with computed pixel coordinates.
#[derive(Debug, Serialize)]
pub struct FrontendPayload {
    pub total_data: crate::math::types::TotalData,
    pub price_mapping: PriceMapping,
    pub open_interest_y: f64,
    pub tape_speed_y: f64,
    pub premium_y: f64,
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
            let (latest_data_opt, pixel_mappers) = {
                let buf = state_for_broadcast.buffer.lock().await;
                (buf.get_latest(), buf.get_pixel_mappers())
            };

            if let Some(latest_data) = latest_data_opt {
                // PRICE PANEL
                let price_mapper = pixel_mappers
                    .price
                    .as_ref()
                    .expect("Price mapper should exist");
                let price_mapping = PriceMapping {
                    open_y: price_mapper.map_value_to_y(latest_data.candle.open),
                    high_y: price_mapper.map_value_to_y(latest_data.candle.high),
                    low_y: price_mapper.map_value_to_y(latest_data.candle.low),
                    close_y: price_mapper.map_value_to_y(latest_data.candle.close),
                    spot_close_y: price_mapper.map_value_to_y(latest_data.candle.spot_close),
                };

                // OTHER PANELS
                let open_interest_mapper = pixel_mappers
                    .open_interest
                    .as_ref()
                    .expect("OI mapper should exist");
                let tape_speed_mapper = pixel_mappers
                    .tape_speed
                    .as_ref()
                    .expect("Tape mapper should exist");
                let premium_mapper = pixel_mappers
                    .premium
                    .as_ref()
                    .expect("Premium mapper should exist");

                let open_interest_y =
                    open_interest_mapper.map_value_to_y(latest_data.imbalance.open_interest);

                // clamp the already‑normalized relative_tape_speed (0–100)
                let raw_speed = latest_data.tape.relative_tape_speed;
                let clamped_speed = raw_speed
                    .max(tape_speed_mapper.min_value)
                    .min(tape_speed_mapper.max_value);
                let tape_speed_y = tape_speed_mapper.map_value_to_y(clamped_speed);

                println!(
                    "TapeSpeed: relative_speed={}, y={}, min={}, max={}",
                    raw_speed,
                    tape_speed_y,
                    tape_speed_mapper.min_value,
                    tape_speed_mapper.max_value
                );

                let premium_y = premium_mapper.map_value_to_y(latest_data.premium.premium);

                // BUILD & BROADCAST
                let payload = FrontendPayload {
                    total_data: latest_data,
                    price_mapping,
                    open_interest_y,
                    tape_speed_y,
                    premium_y,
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

    let app = Router::new().route("/ws", get(handle_ws)).with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], 3001));
    info!("WebSocket server running at ws://{addr}/ws");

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

    // Send an initial payload if available
    if let Some(latest_data) = {
        let buf = state.buffer.lock().await;
        buf.get_latest()
    } {
        let pixel_mappers = {
            let buf = state.buffer.lock().await;
            buf.get_pixel_mappers()
        };

        // reuse the same mapping logic...
        let price_mapper = pixel_mappers.price.as_ref().expect("Price mapper exists");
        let price_mapping = PriceMapping {
            open_y: price_mapper.map_value_to_y(latest_data.candle.open),
            high_y: price_mapper.map_value_to_y(latest_data.candle.high),
            low_y: price_mapper.map_value_to_y(latest_data.candle.low),
            close_y: price_mapper.map_value_to_y(latest_data.candle.close),
            spot_close_y: price_mapper.map_value_to_y(latest_data.candle.spot_close),
        };
        let open_interest_y = pixel_mappers
            .open_interest
            .as_ref()
            .expect("OI mapper exists")
            .map_value_to_y(latest_data.imbalance.open_interest);
        let tape_mapper = pixel_mappers
            .tape_speed
            .as_ref()
            .expect("Tape mapper exists");
        let raw_speed = latest_data.tape.relative_tape_speed;
        let clamped_speed = raw_speed
            .max(tape_mapper.min_value)
            .min(tape_mapper.max_value);
        let tape_speed_y = tape_mapper.map_value_to_y(clamped_speed);
        let premium_y = pixel_mappers
            .premium
            .as_ref()
            .expect("Premium mapper exists")
            .map_value_to_y(latest_data.premium.premium);

        let payload = FrontendPayload {
            total_data: latest_data,
            price_mapping,
            open_interest_y,
            tape_speed_y,
            premium_y,
        };

        if let Ok(json) = serde_json::to_string(&payload) {
            // <-- here we .into() the String
            if let Err(e) = socket.send(Message::Text(json.into())).await {
                error!("Failed to send initial payload: {}", e);
            }
        }
    }

    // Then forward every broadcast
    while let Ok(msg) = rx.recv().await {
        // <-- and here as well:
        if socket.send(Message::Text(msg.into())).await.is_err() {
            info!("Client disconnected");
            break;
        }
    }
}
