//! Loopback acceptance exercise: no browser, chart switch, exchange close, reconnect.
use super::{collection, lifecycle::TaskSupervisor, registry::MarketRegistry};
use crate::{config::Config, domain::Instrument, history::scheduler::HistoryScheduler};
use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        Path, State,
    },
    routing::get,
    Json, Router,
};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
#[derive(Default)]
struct Exchange {
    ids: [AtomicU64; 2],
    connections: [AtomicU64; 2],
    blackout_first: bool,
}
async fn feed(
    State(exchange): State<Arc<Exchange>>,
    Path(kind): Path<usize>,
    ws: WebSocketUpgrade,
) -> axum::response::Response {
    ws.on_upgrade(move |mut socket| async move {
        let connection = exchange.connections[kind].fetch_add(1, Ordering::Relaxed);
        if exchange.blackout_first && connection == 0 {
            // The old socket stops answering pings with a fourteen-hour trade gap.
            // Do not poll recv(): tungstenite would automatically answer the ping.
            let old = crate::domain::time::current_unix_time() - 14 * 3600 * 1000;
            let trade = serde_json::json!({"stream":"btcusdt@trade", "data":{"t":1, "T":old, "p":"100", "q":"1", "m":false}});
            exchange.ids[kind].store(1, Ordering::Relaxed);
            let _ = socket.send(Message::Text(trade.to_string().into())).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
            return;
        }
        let mut interval = tokio::time::interval(Duration::from_millis(20));
        let mut sent = 0;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let id = exchange.ids[kind].fetch_add(1, Ordering::Relaxed) + 1;
                    let trade = serde_json::json!({"stream":"btcusdt@trade", "data":{"t":id, "T":crate::domain::time::current_unix_time(), "p":"100.00", "q":"1.0", "m":false}});
                    if socket.send(Message::Text(trade.to_string().into())).await.is_err() { break; }
                    sent += 1;
                    if connection == 0 && sent == 5 { let _ = socket.send(Message::Close(None)).await; break; }
                }
                message = socket.recv() => match message {
                    Some(Ok(Message::Ping(bytes))) => { let _ = socket.send(Message::Pong(bytes)).await; },
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                    _ => {}
                }
            }
        }
    })
}
#[tokio::test]
async fn service_collects_without_browser_and_recovers_from_forced_exchange_disconnect() {
    exercise_recovery(false).await;
}

#[tokio::test]
async fn both_trade_feeds_recover_after_missed_pong_and_fourteen_hour_data_gap() {
    exercise_recovery(true).await;
}

async fn exercise_recovery(blackout_first: bool) {
    let directory = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let exchange = Arc::new(Exchange {
        blackout_first,
        ..Exchange::default()
    });
    let router = Router::new()
        .route("/feed/{kind}", get(feed))
        .fallback(|| async { Json(serde_json::json!([])) })
        .with_state(exchange.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let mut config = Config::default();
    config.storage.data_dir = directory.path().to_owned();
    config.storage.persist_raw_trades = false;
    config.binance.spot_ws_url = format!("ws://{address}/feed/0?symbol={{symbol}}");
    config.binance.futures_ws_url = format!("ws://{address}/feed/1?symbol={{symbol}}");
    config.binance.api_base_url = format!("http://{address}");
    config.binance.spot_api_base_url = format!("http://{address}");
    config.binance.reconnect_delay_ms = 50;
    // A shorter pong deadline must fire before the next periodic ping. This also
    // makes the old session-scoped timeout fail deterministically on reconnect.
    config.binance.heartbeat_interval_secs = if blackout_first { 4 } else { 1 };
    config.binance.pong_timeout_secs = 1;
    config.aggregation.publish_interval_ms = 50;
    config.aggregation.bybit_spot_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.bybit_perp_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.okx_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.coinbase_spot_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.deribit_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.kraken_spot_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.kraken_perp_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.deribit_ticker_url = "http://127.0.0.1:1".into();
    config.aggregation.kraken_ticker_url = "http://127.0.0.1:1".into();
    config.aggregation.hyperliquid_ws_url = "ws://127.0.0.1:1".into();
    config.aggregation.hyperliquid_api_url = format!("http://{address}");
    config.data_management.enable_indicator_backfill = false;
    config.data_management.enable_daily_reconciliation = false;
    let settings = config.collection.clone();
    let owner = TaskSupervisor::new();
    let selection = HistoryScheduler::service(settings.instruments.clone());
    let markets = MarketRegistry::new(config, owner.clone(), None, selection.clone());
    let runner = tokio::spawn(collection::run(
        markets.clone(),
        selection.clone(),
        owner.clone(),
        settings,
    ));
    let market = tokio::time::timeout(Duration::from_secs(10), markets.wait_market("BTCUSDT"))
        .await
        .unwrap();
    let progress = || market.state.research.events.committed_sequence();
    tokio::time::timeout(Duration::from_secs(10), async {
        while progress() < 30
            || market.state.research.minutes.committed_sequence() == 0
            || exchange
                .connections
                .iter()
                .any(|c| c.load(Ordering::Relaxed) < 2)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("both replacement sockets must resume durable collection");
    assert!(market.state.research.minutes.committed_sequence() > 0);
    if blackout_first {
        let before = progress();
        tokio::time::sleep(Duration::from_millis(2200)).await;
        assert!(
            progress() > before,
            "replacement sockets did not deliver trades"
        );
        assert!(
            exchange
                .connections
                .iter()
                .all(|c| c.load(Ordering::Relaxed) == 2),
            "replacement socket inherited a heartbeat timeout"
        );
    }
    assert!(markets.market("ENAUSDT").is_none());
    let chart = selection.select(Instrument::Ethena);
    let before = progress();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        progress() > before,
        "switching charts paused service collection"
    );
    drop(chart);
    let before = progress();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        progress() > before,
        "closing charts paused service collection"
    );
    owner.trigger();
    tokio::time::timeout(Duration::from_secs(15), runner)
        .await
        .unwrap()
        .unwrap();
    owner.join().await.unwrap();
    server.abort();
    let mut disconnects = 0;
    let mut fresh_trades = [false; 2];
    crate::storage::journal::visit(
        market.state.research.events.directory(),
        "BTCUSDT",
        u64::MAX,
        |record| {
            match record.event {
                crate::storage::journal::Event::Feed { status, .. } if status == "disconnected" => {
                    disconnects += 1
                }
                crate::storage::journal::Event::Trade { trade }
                    if trade.venue == crate::domain::Venue::Binance
                        && trade.timestamp_ms
                            > crate::domain::time::current_unix_time() - 60_000 =>
                {
                    fresh_trades
                        [usize::from(trade.market == crate::domain::MarketKind::Perpetual)] = true;
                }
                _ => {}
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(
        disconnects >= 2,
        "exchange disconnect evidence was not retained"
    );
    assert!(
        fresh_trades.iter().all(|seen| *seen),
        "fresh trades from both feeds must be durable"
    );
}
