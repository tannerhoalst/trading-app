use crate::config::TlsPaths;
use crate::math::open_interest_profile::{OpenInterestProfile, OpenInterestProfileSnapshot};
use crate::math::rolling_week::RollingWeeklyData;
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::State,
    response::IntoResponse,
    routing::get,
    Router,
};
use axum_server::{tls_rustls::RustlsConfig, Handle};
use metrics::counter;
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch, Mutex};
use tracing::{error, info, warn};

#[derive(Debug, Serialize)]
struct HistoricalPayload {
    schema_version: u16,
    r#type: String,
    data: Vec<crate::math::types::TotalData>,
    count: usize,
}

fn historical_payload(data: Vec<crate::math::types::TotalData>) -> Option<HistoricalPayload> {
    if data.is_empty() {
        return None;
    }
    Some(HistoricalPayload {
        schema_version: WS_SCHEMA_VERSION,
        r#type: "historical".to_string(),
        count: data.len(),
        data,
    })
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum WebSocketMessage {
    #[serde(rename = "candle")]
    CandleUpdate {
        time: u64,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    },
    #[serde(rename = "oi")]
    OpenInterestUpdate {
        time: u64,
        value: f64,
        ohlc: crate::math::types::OpenInterestOhlc,
    },
    #[serde(rename = "cvd")]
    CvdUpdate {
        time: u64,
        trade_delta: Option<crate::math::types::TradeDelta>,
        perp_cvd: f64,
        spot_cvd: f64,
    },
    #[serde(rename = "derivatives")]
    DerivativesUpdate {
        time: u64,
        #[serde(flatten)]
        metrics: crate::math::types::DerivativeMetrics,
    },
    #[serde(rename = "bands")]
    BandsUpdate {
        time: u64,
        vwap: f64,
        std: f64,
        outer_upper: f64,
        outer_lower: f64,
        inner_upper: f64,
        inner_lower: f64,
    },
    #[serde(rename = "open_interest_profile")]
    OpenInterestProfileUpdate {
        #[serde(flatten)]
        profile: OpenInterestProfileSnapshot,
    },
    #[serde(rename = "system")]
    SystemEvent {
        event: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        details: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<JsonValue>,
    },
}

pub const WS_SCHEMA_VERSION: u16 = 14;

#[derive(Serialize)]
struct VersionedMessage<'a> {
    schema_version: u16,
    #[serde(flatten)]
    message: &'a WebSocketMessage,
}

impl WebSocketMessage {
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&VersionedMessage {
            schema_version: WS_SCHEMA_VERSION,
            message: self,
        })
    }
}

#[derive(Clone)]
pub struct AppState {
    pub symbol: String,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub shutdown_rx: watch::Receiver<bool>,
    pub max_lag_events: u32,
}

const CLIENT_SEND_TIMEOUT_MS: u64 = 500;

pub async fn run_ws_server(state: AppState, host: String, port: u16, tls: Option<TlsPaths>) {
    let app = Router::new()
        .route("/ws", get(handle_ws))
        .with_state(state.clone());
    let addr = format!("{host}:{port}")
        .parse()
        .expect("Invalid WebSocket bind address");
    let mut shutdown_rx = state.shutdown_rx.clone();
    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    drop(tokio::spawn(async move {
        while !*shutdown_rx.borrow() && shutdown_rx.changed().await.is_ok() {}
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    }));

    match tls {
        Some(paths) => match RustlsConfig::from_pem_file(paths.cert_path, paths.key_path).await {
            Ok(config) => {
                info!("WebSocket server running at wss://{addr}/ws");
                axum_server::bind_rustls(addr, config)
                    .handle(handle)
                    .serve(app.into_make_service())
                    .await
                    .expect("Failed to start WebSocket server");
            }
            Err(error) => error!(%error, "failed to load WebSocket TLS configuration"),
        },
        None => {
            info!("WebSocket server running at ws://{addr}/ws");
            axum_server::bind(addr)
                .handle(handle)
                .serve(app.into_make_service())
                .await
                .expect("Failed to start WebSocket server");
        }
    }
}

async fn handle_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_connection(socket, state))
}

async fn handle_connection(mut socket: WebSocket, state: AppState) {
    let mut rx = state.tx.subscribe();
    let mut shutdown_rx = state.shutdown_rx.clone();
    let mut lag_events = 0u32;
    let protocol = serde_json::json!({
        "schema_version": WS_SCHEMA_VERSION,
        "type": "protocol",
        "symbol": state.symbol,
        "timestamp_unit": "milliseconds"
    });
    if socket
        .send(Message::Text(protocol.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    {
        let buffer = state.buffer.lock().await;
        let total_points = buffer.len();
        if total_points > 0 {
            let mut data = buffer.get_deduplicated_candles();
            for row in &mut data {
                if row.candle_open_time < 1_000_000_000_000 {
                    row.candle_open_time = row.candle_open_time.saturating_mul(1_000);
                }
                if row.current_time < 1_000_000_000_000 {
                    row.current_time = row.current_time.saturating_mul(1_000);
                }
            }
            if let Some(payload) = historical_payload(data) {
                info!(
                    "Sending {} unique candles to new client (from {} total points)",
                    payload.count, total_points
                );
                let Ok(json) = serde_json::to_string(&payload) else {
                    return;
                };
                if socket.send(Message::Text(json.into())).await.is_err() {
                    return;
                }
            }
        }
    }

    let profile = state.open_interest_profile.lock().await.snapshot();
    if !profile.bins.is_empty() {
        let message = WebSocketMessage::OpenInterestProfileUpdate { profile };
        if let Ok(json) = message.to_json() {
            if socket.send(Message::Text(json.into())).await.is_err() {
                return;
            }
        }
    }

    loop {
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || *shutdown_rx.borrow() { break; }
            }
            received = rx.recv() => match received {
                Ok(message) => {
                    if send_with_timeout(&mut socket, message).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(skipped, "client lagged on live channel");
                    counter!("websocket_messages_dropped_total", "channel" => "live", "reason" => "lagged").increment(skipped);
                    lag_events = lag_events.saturating_add(1);
                    if state.max_lag_events > 0 && lag_events >= state.max_lag_events { break; }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}

async fn send_with_timeout(socket: &mut WebSocket, message: String) -> Result<(), ()> {
    match tokio::time::timeout(
        Duration::from_millis(CLIENT_SEND_TIMEOUT_MS),
        socket.send(Message::Text(message.into())),
    )
    .await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(()),
        Err(_) => {
            counter!("websocket_send_timeouts_total", "channel" => "live").increment(1);
            Err(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cvd_message_uses_the_clean_schema() {
        let json = WebSocketMessage::CvdUpdate {
            time: 1,
            trade_delta: None,
            perp_cvd: 2.0,
            spot_cvd: -3.0,
        }
        .to_json()
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema_version"], 14);
        assert_eq!(value["type"], "cvd");
    }
}
