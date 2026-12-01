use super::{
    engine::*,
    journal::{self, Journal},
};
fn snapshot(t: u64) -> Input {
    Input {
        received_ns: t * 1_000_000,
        usable_after_ns: None,
        exchange_ms: t,
        transaction_ms: Some(t),
        event: Event::Snapshot {
            id: 10,
            bids: vec![
                (decimal("100").unwrap(), decimal("2").unwrap()),
                (decimal("99").unwrap(), decimal("5").unwrap()),
            ],
            asks: vec![
                (decimal("100.1").unwrap(), decimal("3").unwrap()),
                (decimal("101").unwrap(), decimal("5").unwrap()),
            ],
        },
    }
}
fn update(t: u64, id: u64, q: &str) -> Input {
    Input {
        received_ns: t * 1_000_000,
        usable_after_ns: None,
        exchange_ms: t,
        transaction_ms: Some(t),
        event: Event::Update {
            first: id,
            last: id,
            previous: id - 1,
            bids: vec![(decimal("100").unwrap(), decimal(q).unwrap())],
            asks: vec![],
        },
    }
}
#[test]
fn exact_decimals_and_cont_price_changes() {
    assert_eq!(decimal("0.00000001").unwrap(), 1);
    for invalid in ["-1", "NaN", "1e-3", "1.000000001", "9223372036854775807"] {
        assert!(decimal(invalid).is_err());
    }
    let q = |v| v * SCALE;
    assert_eq!(
        cont((100, q(2)), (101, q(3)), (100, q(5)), (101, q(1))),
        5.0
    );
    assert_eq!(
        cont((100, q(2)), (101, q(3)), (101, q(5)), (102, q(1))),
        8.0
    );
    assert_eq!(
        cont((100, q(2)), (102, q(3)), (99, q(5)), (101, q(1))),
        -3.0
    );
}
#[test]
fn snapshot_bridge_duplicate_gap_and_recovery() {
    let mut e = Engine::default();
    e.apply(&snapshot(60_000)).unwrap();
    assert!(!e.features(60_000).synchronized);
    e.apply(&update(60_001, 11, "2")).unwrap();
    e.apply(&update(60_002, 12, "7")).unwrap();
    assert_eq!(e.minutes[&60_000].ofi, 5.0);
    e.apply(&update(60_003, 12, "999")).unwrap();
    assert_eq!(e.minutes[&60_000].ofi, 5.0);
    assert_eq!(e.duplicates, 1);
    assert!(e.apply(&update(60_004, 14, "99")).is_err());
    assert!(!e.features(60_004).synchronized);
    e.apply(&snapshot(60_005)).unwrap();
    e.apply(&update(60_006, 11, "2")).unwrap();
    assert_eq!(e.minutes[&60_000].ofi, 5.0); // Reset/bridge never manufactures flow.
}
#[test]
fn atomic_two_sided_update_and_unknown_depth() {
    let mut e = Engine::default();
    let mut s = snapshot(0);
    if let Event::Snapshot { bids, asks, .. } = &mut s.event {
        bids.truncate(1);
        asks.truncate(1);
    }
    e.apply(&s).unwrap();
    e.apply(&update(1, 11, "2")).unwrap();
    let mut u = update(2, 12, "7");
    if let Event::Update { asks, .. } = &mut u.event {
        asks.push((decimal("100.1").unwrap(), decimal("8").unwrap()));
    }
    e.apply(&u).unwrap();
    assert_eq!(e.minutes[&0].ofi, 0.0);
    let f = e.features(2);
    assert!(f.obi[0].is_some());
    assert_eq!(f.obi[2], None);
    assert_eq!(f.obi[3], None);
}
#[test]
fn time_weighted_rollups_and_closed_missing_minute() {
    let mut e = Engine::default();
    e.apply(&snapshot(0)).unwrap();
    e.apply(&update(0, 11, "2")).unwrap();
    for i in 1..=60 {
        e.apply(&update(i * 1000, 11 + i, "2")).unwrap();
    }
    let rows = bars(&e.minutes, 60_000, 60_000, 0);
    assert!(!rows[0].complete); // Initial reset is explicit, not full-interval continuity.
    for i in 61..=120 {
        e.apply(&update(i * 1000, 11 + i, "2")).unwrap();
    }
    let rows = bars(&e.minutes, 60_000, 120_000, 0);
    assert!(rows[1].complete);
    assert_eq!(rows[1].obi[0], Some(-20.0));
    let mut missing = e.minutes.clone();
    missing.remove(&60_000);
    assert!(!bars(&missing, 300_000, 300_000, 0)[0].complete);
    assert_eq!(bars(&missing, 300_000, 300_000, 0)[0].ofi, None);
    assert!(!e.features(122_001).synchronized);
}
#[test]
fn future_events_do_not_change_captured_decision_or_old_bars() {
    let mut e = Engine::default();
    e.apply(&snapshot(0)).unwrap();
    e.apply(&update(0, 11, "2")).unwrap();
    for i in 1..=120 {
        e.apply(&update(i * 1000, 11 + i, "2")).unwrap();
    }
    let before = serde_json::to_value(e.features(120_000)).unwrap();
    let old = serde_json::to_value(&e.minutes[&60_000]).unwrap();
    e.apply(&update(121_000, 132, "50")).unwrap();
    assert_eq!(old, serde_json::to_value(&e.minutes[&60_000]).unwrap());
    assert_ne!(before, serde_json::to_value(e.features(121_000)).unwrap());
    assert_eq!(before["windows"][0]["ofi"], 0.0);
}
#[test]
fn journal_replay_is_identical_and_torn_tail_recovers() {
    use std::io::Write;
    let d = tempfile::tempdir().unwrap();
    let inputs = vec![snapshot(1000), update(1001, 11, "2"), update(1002, 12, "7")];
    let receipt = {
        let mut journal = Journal::open(d.path()).unwrap();
        assert!(Journal::open(d.path()).is_err());
        journal.append(&inputs).unwrap()
    };
    let mut live = Engine::default();
    for input in &inputs {
        live.apply(input).unwrap();
    }
    let mut replay = Engine::default();
    journal::replay(d.path(), |_, input| replay.apply(&input)).unwrap();
    assert_eq!(
        serde_json::to_value(live.features(1002)).unwrap(),
        serde_json::to_value(replay.features(1002)).unwrap()
    );
    std::fs::OpenOptions::new()
        .append(true)
        .open(d.path().join(&receipt.segment))
        .unwrap()
        .write_all(b"torn uncommitted tail")
        .unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(d.path().join("receipts.jsonl"))
        .unwrap()
        .write_all(b"{torn")
        .unwrap();
    drop(Journal::open(d.path()).unwrap());
    assert_eq!(
        std::fs::metadata(d.path().join(receipt.segment))
            .unwrap()
            .len(),
        receipt.length
    );
}
#[test]
fn corrupt_committed_data_fails_closed() {
    use std::io::{Seek, SeekFrom, Write};
    let d = tempfile::tempdir().unwrap();
    let r = {
        let mut j = Journal::open(d.path()).unwrap();
        j.append(&[snapshot(1)]).unwrap()
    };
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open(d.path().join(r.segment))
        .unwrap();
    f.seek(SeekFrom::Start(8)).unwrap();
    f.write_all(&[0xff]).unwrap();
    assert!(Journal::open(d.path()).is_err());
}
#[test]
fn storage_failure_never_returns_a_receipt() {
    let d = tempfile::tempdir().unwrap();
    let mut j = Journal::open(d.path()).unwrap();
    let path = d
        .path()
        .join(format!("{:016}.book.gz", super::now_ms() / 3_600_000));
    std::fs::create_dir(path).unwrap();
    assert!(j.append(&[snapshot(1)]).is_err());
    assert_eq!(
        std::fs::metadata(d.path().join("receipts.jsonl"))
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn disconnect_and_restart_require_a_new_snapshot_and_preserve_replay() {
    use axum::{
        extract::{
            ws::{Message, WebSocketUpgrade},
            State,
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
    #[derive(Clone)]
    struct Exchange {
        sessions: Arc<AtomicU64>,
    }
    async fn snapshot_route(State(e): State<Exchange>) -> Json<serde_json::Value> {
        let id = e.sessions.load(Ordering::SeqCst) * 1000;
        Json(
            serde_json::json!({"lastUpdateId":id,"E":super::now_ms(),"T":super::now_ms(),"bids":[["100","2"],["99","5"]],"asks":[["100.1","3"],["101","5"]]}),
        )
    }
    async fn ws_route(ws: WebSocketUpgrade, State(e): State<Exchange>) -> axum::response::Response {
        let session = e.sessions.fetch_add(1, Ordering::SeqCst) + 1;
        ws.on_upgrade(move |mut socket|async move {
            for n in 1..=100u64 {
                tokio::time::sleep(Duration::from_millis(30)).await;
                if session==1 && n==15 {let _=socket.send(Message::Close(None)).await;return;}
                let id=session*1000+n;
                let data=serde_json::json!({"e":"depthUpdate","s":"BTCUSDT","E":super::now_ms(),"T":super::now_ms(),"U":id,"u":id,"pu":id-1,"b":[["100",if n%2==0 {"4"} else {"2"}]],"a":[]});
                if socket.send(Message::Text(data.to_string().into())).await.is_err(){return;}
            }
        })
    }
    let exchange = Exchange {
        sessions: Arc::new(AtomicU64::new(0)),
    };
    let app = Router::new()
        .route("/depth", get(snapshot_route))
        .route("/ws", get(ws_route))
        .with_state(exchange.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let d = tempfile::tempdir().unwrap();
    let config = super::Config {
        enabled: true,
        websocket_url: format!("ws://{address}/ws"),
        snapshot_url: format!("http://{address}/depth"),
    };
    for iteration in 0..2 {
        let hub = super::Hub::new(d.path(), "BTCUSDT", config.clone());
        let (stop, shutdown) = tokio::sync::watch::channel(false);
        let collector = tokio::spawn(hub.clone().run(shutdown));
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let s = hub.state.lock().unwrap();
                if exchange.sessions.load(Ordering::SeqCst) >= 2 + iteration
                    && s.engine.synchronized
                    && s.transport_error.is_none()
                    && s.revision > 1
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        stop.send_replace(true);
        collector.await.unwrap();
        let mut replay = Engine::default();
        journal::replay(&d.path().join("orderbook/live"), |_, input| {
            let _ = replay.apply(&input);
            Ok(())
        })
        .unwrap();
        let s = hub.state.lock().unwrap();
        assert_eq!(
            serde_json::to_value(&s.engine.minutes).unwrap(),
            serde_json::to_value(&replay.minutes).unwrap()
        );
        assert!(!s.engine.synchronized);
    }
    server.abort();
}

#[tokio::test]
async fn decision_api_rejects_stale_inputs_and_requires_full_warmup() {
    use tower::ServiceExt;
    let d = tempfile::tempdir().unwrap();
    let hub = super::Hub::new(d.path(), "BTCUSDT", super::Config::default());
    let now = super::now_ms();
    {
        let mut state = hub.state.lock().unwrap();
        state.engine.apply(&snapshot(now - 40_000)).unwrap();
        state.engine.apply(&update(now - 40_000, 11, "2")).unwrap();
        for n in 1..=40 {
            state
                .engine
                .apply(&update(now - 40_000 + n * 1000, 11 + n, "2"))
                .unwrap();
        }
        state.published_at_ms = now;
        state.error = None;
        state.transport_error = None;
    }
    let inputs = [snapshot(now - 40_000), update(now - 40_000, 11, "2")];
    let mut journal = Journal::open(d.path()).unwrap();
    let receipt = journal.append(&inputs).unwrap();
    hub.state.lock().unwrap().receipt = Some(receipt.clone());
    let quote_request = || {
        axum::http::Request::builder()
            .uri("/orderbook/quote")
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let response = hub.clone().router().oneshot(quote_request()).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let quote: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        quote["id"],
        format!("book:{}:{}", receipt.segment, receipt.offset)
    );
    assert_eq!(quote["liquidity"], "observed_best_bid_ask");
    assert_eq!(quote["bids"][0], serde_json::json!(["100", "2"]));
    hub.error("test disconnect".into());
    assert_eq!(
        hub.clone()
            .router()
            .oneshot(quote_request())
            .await
            .unwrap()
            .status(),
        503
    );
    hub.state.lock().unwrap().transport_error = None;
    let request = || {
        axum::http::Request::builder()
            .uri("/orderbook?decision=true")
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let response = hub.clone().router().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), 200);
    {
        let mut state = hub.state.lock().unwrap();
        state.published_at_ms = now - 10_000;
    }
    let response = hub.router().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), 503);
}
#[test]
fn captured_prefix_replay_cannot_see_later_inputs() {
    let d = tempfile::tempdir().unwrap();
    let mut j = Journal::open(d.path()).unwrap();
    let first = j
        .append(&[snapshot(1000), update(1001, 11, "2"), update(1002, 12, "7")])
        .unwrap();
    j.append(&[update(1003, 13, "999")]).unwrap();
    let key = format!("{}:{}:{}", first.segment, first.offset, first.sha256);
    let mut engine = Engine::default();
    journal::replay_through(d.path(), &key, |_, input| engine.apply(&input)).unwrap();
    assert_eq!(engine.minutes[&0].ofi, 5.0);
    assert_eq!(engine.features(1002).last_update_id.as_deref(), Some("12"));
}

#[test]
fn stale_exchange_observations_cannot_accumulate_complete_chart_coverage() {
    let mut e = Engine::default();
    e.apply(&snapshot(60_000)).unwrap();
    e.apply(&update(60_001, 11, "2")).unwrap();
    for n in 1..=120 {
        let mut input = update(60_001 + n * 1000, 11 + n, "2");
        input.exchange_ms = 1;
        e.apply(&input).unwrap();
    }
    let rows = bars(&e.minutes, 60_000, 180_001, 0);
    assert!(rows.iter().all(|row| !row.complete));
    assert!(e.features(180_001).windows.iter().all(|w| w.ofi.is_none()));
}

#[test]
fn execution_projection_exposes_only_final_durable_quotes_and_records_gaps() {
    let d = tempfile::tempdir().unwrap();
    let mut j = Journal::open(d.path()).unwrap();
    j.set_capture(&serde_json::json!({"symbol":"BTCUSDT","venue":"binance","market":"perpetual","artifact_sha256":super::artifact()})).unwrap();
    let t = super::now_ms().saturating_sub(20);
    let first = j
        .append(&[snapshot(t), update(t + 1, 11, "2"), update(t + 2, 12, "7")])
        .unwrap();
    j.append(&[update(t + 3, 14, "999")]).unwrap();
    let last = j
        .append(&[snapshot(t + 4), update(t + 5, 11, "4")])
        .unwrap();
    drop(j);
    let path = d.path().join("quotes.jsonl");
    let manifest = execution::export(
        d.path(),
        first.durable_available_at_ms,
        last.durable_available_at_ms,
        &path,
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(manifest["sha256"], journal::hash(&bytes));
    let rows: Vec<serde_json::Value> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let left = execution::export(
        d.path(),
        t,
        first.durable_available_at_ms,
        &d.path().join("left.jsonl"),
    )
    .unwrap();
    assert_eq!(left["end_cursor"], manifest["start_cursor"]);
    assert!(!left["end_cursor"].is_null());
    assert_eq!(left["observed_to_ms"], first.durable_available_at_ms);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["bids"][0], serde_json::json!(["100", "7"]));
    assert_eq!(rows[0]["available_at_ms"], first.durable_available_at_ms);
    assert_eq!(rows[1]["type"], "disconnect");
    assert_eq!(rows[2]["bids"][0], serde_json::json!(["100", "4"]));
}

#[test]
fn scheduled_book_uses_only_the_last_durable_prefix_and_accepts_quiet_flow() {
    let slot = crate::features::last_slot(super::now_ms()).unwrap();
    let mut e = Engine::default();
    e.apply(&snapshot(slot - 32_000)).unwrap();
    for n in 0..=32 {
        e.apply(&update(slot - 32_000 + n * 1_000, 11 + n, "2"))
            .unwrap();
    }
    let r = journal::Receipt {
        schema: 1,
        artifact_sha256: super::artifact().into(),
        capture_id: "1".into(),
        segment: "fixture".into(),
        offset: 0,
        length: 1,
        sha256: "a".repeat(64),
        input_cutoff_ns: "0".into(),
        durable_available_at_ms: slot,
    };
    let mut book = execution::ScheduledBook::default();
    book.before(slot, &e, Some(&r));
    assert_ne!(book.cutoff, Some(slot));
    assert!(book.before(slot + 1, &e, Some(&r)));
    let point = book.observation.clone().unwrap();
    assert_eq!(point["as_of_ms"], slot);
    assert_eq!(point["normalized_ofi_30s"], 0.);
    e.apply(&update(slot + 1, 44, "9")).unwrap();
    assert!(!book.before(slot + 2, &e, Some(&r)));
    assert_eq!(book.observation, Some(point));
    assert!(book.before(slot + 300_001, &e, Some(&r)));
    assert!(book.observation.is_none());
}
