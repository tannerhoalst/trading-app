use super::protocol::*;
use crate::config::TlsPaths;
use crate::indicators::open_interest_profile::OpenInterestProfile;
use crate::storage::minute_buffer::RollingWeeklyData;
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::{Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
};
use axum_server::{tls_rustls::RustlsConfig, Handle};
use metrics::counter;
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch, Mutex};
use tracing::{error, info, warn};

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

#[derive(Clone)]
pub struct MarketStates {
    pub default_symbol: String,
    pub markets: Arc<std::collections::BTreeMap<String, AppState>>,
    pub(crate) history_scheduler: crate::history::scheduler::HistoryScheduler,
}

#[derive(serde::Deserialize)]
struct MarketQuery {
    symbol: Option<String>,
}

fn market_router(state: MarketStates) -> Router {
    Router::new().route("/ws", get(handle_ws)).with_state(state)
}

pub async fn run_ws_server(state: MarketStates, host: String, port: u16, tls: Option<TlsPaths>) {
    let app = market_router(state.clone());
    let addr = format!("{host}:{port}")
        .parse()
        .expect("Invalid WebSocket bind address");
    let mut shutdown_rx = state.markets[&state.default_symbol].shutdown_rx.clone();
    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    let shutdown_task = tokio::spawn(async move {
        while !*shutdown_rx.borrow() && shutdown_rx.changed().await.is_ok() {}
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    });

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
    shutdown_task.abort();
    let _ = shutdown_task.await;
}

async fn handle_ws(
    ws: WebSocketUpgrade,
    State(states): State<MarketStates>,
    Query(query): Query<MarketQuery>,
) -> axum::response::Response {
    let symbol = query.symbol.as_deref().unwrap_or(&states.default_symbol);
    let Some(state) = states.markets.get(symbol).cloned() else {
        return (StatusCode::BAD_REQUEST, "unsupported market symbol").into_response();
    };
    let available_symbols = states.markets.keys().cloned().collect();
    ws.on_upgrade(move |socket| async move {
        // Only an accepted connection selects downloads. The guard releases selection on exit.
        let _selection = crate::domain::Instrument::from_symbol(&state.symbol)
            .map(|instrument| states.history_scheduler.select(instrument));
        handle_connection(socket, state, available_symbols).await;
    })
    .into_response()
}

async fn handle_connection(mut socket: WebSocket, state: AppState, available_symbols: Vec<String>) {
    let mut rx = state.tx.subscribe();
    let mut shutdown_rx = state.shutdown_rx.clone();
    let mut lag_events = 0u32;
    let protocol = serde_json::json!({
        "schema_version": WS_SCHEMA_VERSION,
        "type": "protocol",
        "symbol": state.symbol,
        "available_symbols": available_symbols,
        "timestamp_unit": "milliseconds",
        "base_asset": crate::domain::Instrument::from_symbol(&state.symbol).map(|market| market.base()),
        "price_decimals": crate::domain::Instrument::from_symbol(&state.symbol).map(|market| market.price_decimals())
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
            incoming = socket.recv() => {
                if matches!(incoming, None | Some(Err(_)) | Some(Ok(Message::Close(_)))) {
                    break;
                }
            }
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

    #[tokio::test]
    async fn websocket_market_selection_isolates_channels_and_rejects_unknown_symbols() {
        use futures_util::StreamExt;
        let (shutdown, shutdown_rx) = watch::channel(false);
        let mut markets = std::collections::BTreeMap::new();
        for instrument in crate::domain::Instrument::ALL {
            let (tx, _) = broadcast::channel(16);
            markets.insert(
                instrument.symbol().to_owned(),
                AppState {
                    symbol: instrument.symbol().into(),
                    buffer: Arc::new(Mutex::new(RollingWeeklyData::new())),
                    tx,
                    open_interest_profile: Arc::new(Mutex::new(OpenInterestProfile::new(
                        instrument.profile_bin_size(),
                        70.0,
                        chrono::NaiveTime::from_hms_opt(13, 30, 0).unwrap(),
                    ))),
                    shutdown_rx: shutdown_rx.clone(),
                    max_lag_events: 3,
                },
            );
        }
        let markets = Arc::new(markets);
        let scheduler = crate::history::scheduler::HistoryScheduler::new();
        let btc_history = scheduler.begin(crate::domain::Instrument::Bitcoin);
        let ena_history = scheduler.begin(crate::domain::Instrument::Ethena);
        let app = market_router(MarketStates {
            default_symbol: "BTCUSDT".into(),
            markets: markets.clone(),
            history_scheduler: scheduler,
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (mut btc, _) = tokio_tungstenite::connect_async(format!("ws://{address}/ws"))
            .await
            .unwrap();
        let (mut ena, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/ws?symbol=ENAUSDT"))
                .await
                .unwrap();
        for (socket, expected) in [(&mut btc, "BTCUSDT"), (&mut ena, "ENAUSDT")] {
            let frame = socket.next().await.unwrap().unwrap().into_text().unwrap();
            let frame: serde_json::Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(frame["symbol"], expected);
        }
        markets["BTCUSDT"].tx.send("bitcoin-only".into()).unwrap();
        markets["ENAUSDT"].tx.send("ethena-only".into()).unwrap();
        assert_eq!(
            btc.next().await.unwrap().unwrap().into_text().unwrap(),
            "bitcoin-only"
        );
        assert_eq!(
            ena.next().await.unwrap().unwrap().into_text().unwrap(),
            "ethena-only"
        );
        assert!(tokio::time::timeout(Duration::from_millis(30), ena.next())
            .await
            .is_err());
        let unknown = tokio_tungstenite::connect_async(format!("ws://{address}/ws?symbol=UNKNOWN"))
            .await
            .unwrap_err();
        assert!(unknown.to_string().contains("400"));
        // The last accepted chart connection wins, even after an invalid request.
        drop(
            tokio::time::timeout(Duration::from_secs(1), ena_history.acquire())
                .await
                .unwrap(),
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(30), btc_history.acquire())
                .await
                .is_err()
        );
        drop(ena_history);
        // Completion must not select BTC while the ENA chart remains connected.
        assert!(
            tokio::time::timeout(Duration::from_millis(30), btc_history.acquire())
                .await
                .is_err()
        );
        ena.close(None).await.unwrap();
        // Closing ENA returns selection to the still-connected BTC chart.
        drop(
            tokio::time::timeout(Duration::from_secs(1), btc_history.acquire())
                .await
                .unwrap(),
        );
        btc.close(None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), btc_history.acquire())
                .await
                .is_err()
        );
        shutdown.send(true).unwrap();
        server.abort();
    }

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
