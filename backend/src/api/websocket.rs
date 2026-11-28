use super::protocol::*;
use crate::config::TlsPaths;
use crate::indicators::open_interest_profile::OpenInterestProfile;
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
    pub features: crate::features::FeatureHub,
    pub orderbook: crate::orderbook::Hub,
    pub tx: broadcast::Sender<String>,
    pub open_interest_profile: Arc<Mutex<OpenInterestProfile>>,
    pub shutdown_rx: watch::Receiver<bool>,
}

const CLIENT_SEND_TIMEOUT_MS: u64 = 5_000;
// Bound memory retained by independent slow sends, across all markets.
static CLIENT_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32);

#[derive(Clone)]
pub struct MarketStates {
    pub default_symbol: String,
    pub(crate) markets: crate::app::registry::MarketRegistry,
    pub(crate) shutdown_rx: watch::Receiver<bool>,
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
    let mut shutdown_rx = state.shutdown_rx.clone();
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
    if !states.markets.contains(symbol) {
        return (StatusCode::BAD_REQUEST, "unsupported market symbol").into_response();
    }
    let Ok(slot) = CLIENT_SLOTS.try_acquire() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "chart connection capacity reached",
        )
            .into_response();
    };
    let symbol = symbol.to_owned();
    let available_symbols = states.markets.symbols();
    ws.max_message_size(4096).on_upgrade(move |mut socket| async move {
        let _slot = slot;
        // Selection belongs to connection order, even if local restoration is slow.
        let _selection = crate::domain::Instrument::from_symbol(&symbol)
            .map(|instrument| states.history_scheduler.select(instrument));
        let mut shutdown = states.shutdown_rx.clone();
        let initialization = states.markets.open_chart(&symbol);
        tokio::pin!(initialization);
        let state = loop {
            tokio::select! {
                biased;
                () = crate::app::lifecycle::wait_for_shutdown(&mut shutdown) => return,
                incoming = socket.recv() => {
                    if matches!(incoming, None | Some(Err(_)) | Some(Ok(Message::Close(_)))) { return; }
                }
                result = &mut initialization => match result {
                    Ok(state) => break state,
                    Err(error) => {
                        error!(event = "market.initialization_failed", %symbol, %error, "could not initialize selected chart");
                        let _ = socket.send(Message::Close(None)).await;
                        return;
                    }
                },
            }
        };
        handle_connection(socket, state, available_symbols).await;
    })
    .into_response()
}

async fn handle_connection(mut socket: WebSocket, state: AppState, available_symbols: Vec<String>) {
    let mut rx = state.tx.subscribe();
    let mut shutdown_rx = state.shutdown_rx.clone();
    let protocol = serde_json::json!({
        "schema_version": WS_SCHEMA_VERSION,
        "type": "protocol",
        "symbol": state.symbol,
        "available_symbols": available_symbols,
        "timestamp_unit": "milliseconds",
        "feature_schema_version": crate::research::FEATURE_SCHEMA,
        "feature_stream_schema": 2,
        "compact_feature_overlays": true,
        "orderbook_schema": crate::orderbook::engine::SCHEMA,
        "feature_artifact_sha256": crate::research::feature_hash(),
        "base_asset": crate::domain::Instrument::from_symbol(&state.symbol).map(|market| market.base()),
        "price_decimals": crate::domain::Instrument::from_symbol(&state.symbol).map(|market| market.price_decimals())
    });
    if send_with_timeout(&mut socket, protocol.to_string())
        .await
        .is_err()
    {
        return;
    }

    let profile = state.open_interest_profile.lock().await.snapshot();
    if !profile.bins.is_empty() {
        let message = WebSocketMessage::OpenInterestProfileUpdate { profile };
        if let Ok(json) = message.to_json() {
            if send_with_timeout(&mut socket, json).await.is_err() {
                return;
            }
        }
    }

    let mut features = state
        .features
        .subscribe("5m")
        .expect("default feature timeframe");
    let mut subscription_id = None;
    let mut delivered = None;
    let mut compact_overlays = false;
    let mut book_subscription = None;
    let mut book_cursor = None;
    let mut book_tick = tokio::time::interval(Duration::from_secs(1));
    book_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(command) = serde_json::from_str::<FeatureSubscription>(&text) else { break; };
                        if command.kind != "subscribe_features" || command.subscription_id > 9_007_199_254_740_991 { break; }
                        let Some(receiver) = state.features.subscribe(&command.timeframe) else { break; };
                        features = receiver;
                        features.mark_changed();
                        subscription_id = Some(command.subscription_id);
                        delivered = None;
                        compact_overlays = command.compact_overlays;
                        book_subscription = command.orderbook.then_some((command.timeframe, command.subscription_id));
                        book_cursor = None;
                    }
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                    _ => {}
                }
            }
            _ = book_tick.tick(), if book_subscription.is_some() => {
                let (timeframe,id) = book_subscription.as_ref().unwrap();
                let interval = match timeframe.as_str() {"1m"=>60_000,"5m"=>300_000,"15m"=>900_000,"30m"=>1_800_000,"1h"=>3_600_000,"4h"=>14_400_000,_=>86_400_000};
                let (epoch,revision,from) = book_cursor.clone().map_or((None,None,None), |(e,r,t): (String,u64,u64)| (Some(e),Some(r),Some(t.saturating_sub(interval))));
                let q=crate::orderbook::Query {timeframe:timeframe.clone(),from,epoch,revision,decision:false};
                let (_,mut message)=crate::orderbook::publication(&state.orderbook,&q,interval);
                book_cursor=Some((message["epoch"].as_str().unwrap().to_owned(),message["revision"].as_u64().unwrap(),message["features"]["input_received_ms"].as_u64().unwrap()));
                message["type"]="orderbook_features".into();
                message["schema_version"]=WS_SCHEMA_VERSION.into();
                message["subscription_id"]=(*id).into();
                if send_with_timeout(&mut socket,message.to_string()).await.is_err() {break;}
            }
            result = shutdown_rx.changed() => {
                if result.is_err() || *shutdown_rx.borrow() { break; }
            }
            result = features.changed(), if subscription_id.is_some() => {
                if result.is_err() { break; }
                let publication = features.borrow_and_update().clone();
                let id = subscription_id.unwrap();
                let message = match publication.filter(|p| p.is_fresh()) {
                    Some(publication) => {
                        let previous = delivered.replace(publication.revision);
                        // Snapshot serialization on reconnect can span several MB. Keep it off the async collector threads.
                        match tokio::task::spawn_blocking(move || {
                            let text = publication.message_since(previous, compact_overlays);
                            format!("{{\"subscription_id\":{id},{}", &text[1..])
                        }).await {
                            Ok(message) => message,
                            Err(_) => break,
                        }
                    }
                    None => {
                        delivered = None;
                        serde_json::json!({"type":"feature_status", "schema_version":WS_SCHEMA_VERSION,
                            "subscription_id":id, "status":"waiting"}).to_string()
                    }
                };
                if send_with_timeout(&mut socket, message).await.is_err() { break; }
            }
            received = rx.recv() => match received {
                Ok(message) => {
                    // Charts consume computed features. Profiles and service status are already
                    // server-owned and keep their independent publication channel.
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&message) {
                        if matches!(value["type"].as_str(), Some("open_interest_profile" | "system"))
                            && send_with_timeout(&mut socket, message).await.is_err() { break; }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(skipped, "client lagged on profile channel");
                    counter!("websocket_messages_dropped_total", "channel" => "live", "reason" => "lagged").increment(skipped);
                    break;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FeatureSubscription {
    #[serde(rename = "type")]
    kind: String,
    timeframe: String,
    subscription_id: u64,
    #[serde(default)]
    orderbook: bool,
    #[serde(default)]
    compact_overlays: bool,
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
        let directory = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::default();
        config.storage.data_dir = directory.path().join("data");
        config.markets = crate::domain::Instrument::ALL.to_vec();
        config.binance.api_base_url = "http://127.0.0.1:1".into();
        config.binance.spot_api_base_url = "http://127.0.0.1:1".into();
        config.data_management.enable_indicator_backfill = false;
        let owner = crate::app::lifecycle::TaskSupervisor::new();
        let scheduler = crate::history::scheduler::HistoryScheduler::new();
        let markets = crate::app::registry::MarketRegistry::new(
            config,
            owner.clone(),
            None,
            scheduler.clone(),
        );
        let btc_history = scheduler.begin(crate::domain::Instrument::Bitcoin);
        let ena_history = scheduler.begin(crate::domain::Instrument::Ethena);
        let app = market_router(MarketStates {
            default_symbol: "BTCUSDT".into(),
            markets: markets.clone(),
            history_scheduler: scheduler,
            shutdown_rx: owner.subscribe(),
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
        markets
            .market("BTCUSDT")
            .unwrap()
            .publisher
            .live_tx
            .send(r#"{"type":"system","message":"bitcoin-only"}"#.into())
            .unwrap();
        markets
            .market("ENAUSDT")
            .unwrap()
            .publisher
            .live_tx
            .send(r#"{"type":"system","message":"ethena-only"}"#.into())
            .unwrap();
        assert_eq!(
            btc.next().await.unwrap().unwrap().into_text().unwrap(),
            r#"{"type":"system","message":"bitcoin-only"}"#
        );
        assert_eq!(
            ena.next().await.unwrap().unwrap().into_text().unwrap(),
            r#"{"type":"system","message":"ethena-only"}"#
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
        owner.trigger();
        owner.join().await.unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn a_lagged_profile_channel_closes_the_socket_for_resubscription() {
        use futures_util::StreamExt;
        let directory = tempfile::tempdir().unwrap();
        let ctx = crate::app::test_market(directory.path());
        let row: crate::domain::TotalData = serde_json::from_value(serde_json::json!({
            "candle_open_time": 1_790_812_800, "current_time": 1_790_812_800_000_u64,
            "candle": {"open":100,"high":100,"low":100,"close":100,"volume":1},
            "open_interest":0,"cumulative_perp_volume_delta":0,"cumulative_spot_volume_delta":0
        }))
        .unwrap();
        ctx.state.buffer.lock().await.push(row);
        let (tx, _) = broadcast::channel(2);
        let state = AppState {
            symbol: "BTCUSDT".into(),
            features: ctx.state.research.features.clone(),
            orderbook: ctx.state.orderbook.clone(),
            tx: tx.clone(),
            open_interest_profile: ctx.state.open_interest_profile.clone(),
            shutdown_rx: ctx.session.shutdown_rx.clone(),
        };
        let router = Router::new()
            .route(
                "/ws",
                get(
                    |ws: WebSocketUpgrade, State(state): State<AppState>| async {
                        ws.on_upgrade(move |socket| {
                            handle_connection(socket, state, vec!["BTCUSDT".into()])
                        })
                    },
                ),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let url = format!("ws://{address}/ws");
        let (mut socket, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        for expected in ["protocol"] {
            let message: serde_json::Value =
                serde_json::from_str(&socket.next().await.unwrap().unwrap().into_text().unwrap())
                    .unwrap();
            assert_eq!(message["type"], expected);
        }
        // No awaits: the two-message broadcast buffer necessarily overflows on this runtime.
        for _ in 0..16 {
            tx.send("{}".into()).unwrap();
        }
        let closed = tokio::time::timeout(Duration::from_secs(1), socket.next())
            .await
            .unwrap();
        assert!(matches!(
            closed,
            None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_)))
        ));
        let (mut restored, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        restored.next().await.unwrap().unwrap();
        restored.close(None).await.unwrap();
        server.abort();
    }

    #[test]
    fn cvd_message_uses_the_clean_schema() {
        let json = WebSocketMessage::CvdUpdate {
            revision: 1,
            time: crate::domain::time::UnixMillis(1),
            trade_delta: None,
        }
        .to_json()
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema_version"], 19);
        assert_eq!(value["type"], "cvd");
    }
}
