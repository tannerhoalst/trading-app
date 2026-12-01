use super::{lifecycle::TaskSupervisor, persistence::Persistence, state::AppContext};
use crate::{
    config::Config,
    domain::time::current_unix_time,
    domain::{Candle, DataProvenance, MetricSource, TotalData},
    metrics::MetricsCollector,
    storage::{checkpoints, minutes},
};
use std::sync::Arc;

fn app(directory: &std::path::Path) -> AppContext {
    let mut config = Config::default();
    config.storage.data_dir = directory.to_path_buf();
    config.binance.api_base_url = "http://127.0.0.1:1".into();
    config.binance.spot_api_base_url = "http://127.0.0.1:1".into();
    AppContext::new(config, Arc::new(MetricsCollector::new())).unwrap()
}
fn row(time_ms: u64) -> TotalData {
    TotalData {
        oi_five_minute: None,
        perp_bands: None,
        candle_checked_at_ms: 0,
        revisions: Default::default(),
        candle_open_time_secs: time_ms / 1_000,
        current_time_ms: time_ms + 59_999,
        candle: Candle {
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            volume: 1.0,
        },
        open_interest: 0.0,
        open_interest_ohlc: None,
        trade_delta: Some(crate::domain::TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            coverage_mask: 0,
            finalized: false,
            spot: 2.0,
            perp: 5.0,
            trade_count: Some(7),
            perp_volume: Some(10.0),
            spot_volume: Some(10.0),
            complete: true,
        }),
        cumulative_perp_volume_delta: 5.0,
        cumulative_spot_volume_delta: 2.0,
        funding: Default::default(),
        provenance: DataProvenance {
            candle: MetricSource::LiveStream,
            perp_cvd: MetricSource::LiveStream,
            spot_cvd: MetricSource::LiveStream,
            ..Default::default()
        },
    }
}

#[tokio::test]
async fn local_history_restores_without_a_working_exchange_api() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(directory.path());
    let market = app.market_context(&TaskSupervisor::new());
    let now = current_unix_time();
    let saved = row(now / 60_000 * 60_000 - 60_000);
    let session = market
        .state
        .builder
        .lock()
        .await
        .session_start_for(saved.candle_open_time_secs * 1_000);
    minutes::append(
        &minutes::minute_rows_path(directory.path(), session),
        session,
        now,
        &saved,
    )
    .unwrap();
    let count = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::history::bootstrap::restore_local(&market),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(count, 1);
    let rows = market.state.buffer.lock().await.get_all_data();
    assert_eq!(rows[0].trade_delta.unwrap().spot, 2.0);
    assert_eq!(rows[0].trade_delta.unwrap().perp, 5.0);
    assert_eq!(rows[0].provenance.candle, MetricSource::PersistedLive);
}

#[tokio::test]
async fn saves_all_pending_minutes_in_their_own_week_and_late_corrections() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(directory.path());
    let market = app.market_context(&TaskSupervisor::new());
    let now = current_unix_time();
    let session = market.state.builder.lock().await.session_start_for(now) - 7 * 24 * 60 * 60_000;
    // Rows on either side of a historical weekly boundary, both already closed.
    let previous = session - 7 * 24 * 60 * 60_000;
    let before = row(session - 120_000);
    let after = row((session + 60_000).min(now / 60_000 * 60_000 - 60_000));
    let second = row(session - 60_000);
    market
        .state
        .buffer
        .lock()
        .await
        .replace_all(vec![before.clone(), second, after.clone()]);
    let writer = Persistence::new(directory.path().to_path_buf(), 60);
    // Concurrent callers use one writer and cannot race on the checkpoint's temporary file.
    let (first, second) = tokio::join!(writer.save(&market.state), writer.save(&market.state));
    first.unwrap();
    second.unwrap();
    let previous_path = minutes::minute_rows_path(directory.path(), previous);
    let current_path = minutes::minute_rows_path(directory.path(), session);
    assert_eq!(minutes::load(&previous_path, previous).unwrap().len(), 2);
    assert_eq!(minutes::load(&current_path, session).unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(&previous_path)
            .unwrap()
            .lines()
            .count(),
        2
    );
    let metrics = crate::domain::FundingMetrics {
        funding_rate: Some(0.002),
        ..Default::default()
    };
    market
        .state
        .buffer
        .lock()
        .await
        .update_funding(before.candle_open_time_secs, metrics);
    writer.save(&market.state).await.unwrap();
    let restored = minutes::load(&previous_path, previous).unwrap();
    assert_eq!(restored[0].funding.funding_rate, Some(0.002));
    // A final pass must not duplicate already persisted rows.
    writer.save(&market.state).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&previous_path)
            .unwrap()
            .lines()
            .count(),
        3
    );
    let _ = checkpoints::load(&checkpoints::checkpoint_path(directory.path())).unwrap();
}

#[tokio::test]
async fn local_price_restore_includes_hidden_warmup_before_display_history() {
    let directory = tempfile::tempdir().unwrap();
    let app = app(directory.path());
    let market = app.market_context(&TaskSupervisor::new());
    let now = current_unix_time() / 60_000 * 60_000;
    for days in [1, 18, 20] {
        let saved = row(now - days * 24 * 60 * 60_000);
        let session = market
            .state
            .builder
            .lock()
            .await
            .session_start_for(saved.candle_open_time_secs * 1_000);
        minutes::append(
            &minutes::minute_rows_path(directory.path(), session),
            session,
            now,
            &saved,
        )
        .unwrap();
    }
    assert_eq!(
        crate::history::bootstrap::restore_local(&market)
            .await
            .unwrap(),
        2
    );
    let rows = market.state.buffer.lock().await.get_all_data();
    assert_eq!(
        rows[0].candle_open_time_secs,
        (now - 18 * 24 * 60 * 60_000) / 1_000
    );
}

#[tokio::test]
async fn bitcoin_and_ethena_history_restore_from_separate_storage() {
    use crate::domain::Instrument;
    let directory = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    config.storage.data_dir = directory.path().to_path_buf();
    let time = current_unix_time() / 60_000 * 60_000 - 60_000;
    for instrument in Instrument::ALL {
        let app = AppContext::for_instrument(&config, instrument).unwrap();
        let market = app.market_context(&TaskSupervisor::new());
        let mut saved = row(time);
        let price = if instrument == Instrument::Bitcoin {
            65000.0
        } else {
            0.18735
        };
        saved.candle = Candle {
            open: price,
            high: price,
            low: price,
            close: price,
            volume: 1.0,
        };
        market.state.buffer.lock().await.replace_all(vec![saved]);
        let path = market.state.storage.lock().await.data_dir();
        if instrument == Instrument::Bitcoin {
            assert_eq!(path, directory.path());
        } else {
            assert_eq!(path, directory.path().join("markets/ENAUSDT"));
        }
        Persistence::new(path, 60)
            .save(&market.state)
            .await
            .unwrap();
    }
    for instrument in Instrument::ALL {
        let app = AppContext::for_instrument(&config, instrument).unwrap();
        let market = app.market_context(&TaskSupervisor::new());
        assert_eq!(
            crate::history::bootstrap::restore_local(&market)
                .await
                .unwrap(),
            1
        );
        let rows = market.state.buffer.lock().await.get_all_data();
        assert_eq!(
            rows[0].candle.close,
            if instrument == Instrument::Bitcoin {
                65000.0
            } else {
                0.18735
            }
        );
    }
}

#[tokio::test]
async fn price_download_waits_for_selection_and_pauses_between_pages() {
    use crate::{
        app::{lifecycle::TaskSupervisor, state::AppContext},
        config::Config,
        domain::Instrument,
        history::scheduler::HistoryScheduler,
        metrics::MetricsCollector,
    };
    use axum::{extract::Query, routing::get, Json, Router};
    use std::{collections::HashMap, time::Duration};
    let (requests, mut received) = tokio::sync::mpsc::unbounded_channel();
    let finish_first = Arc::new(tokio::sync::Notify::new());
    let release = finish_first.clone();
    const MINUTE: u64 = 60_000;
    let first_time = 1_800_000_000_000u64;
    let app = Router::new().route(
        "/fapi/v1/klines",
        get(move |Query(query): Query<HashMap<String, String>>| {
            let requests = requests.clone();
            let release = release.clone();
            async move {
                let time: u64 = query["startTime"].parse().unwrap();
                requests.send(time).unwrap();
                if time == first_time {
                    release.notified().await;
                }
                Json(serde_json::json!([[
                    time,
                    "100",
                    "101",
                    "99",
                    "100",
                    "1",
                    time + 59_999,
                    "100"
                ]]))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    config.storage.data_dir = directory.path().into();
    config.binance.api_base_url = format!("http://{address}");
    let app = AppContext::new(config, Arc::new(MetricsCollector::new())).unwrap();
    let market = app.market_context(&TaskSupervisor::new());
    let scheduler = HistoryScheduler::new();
    let pass = scheduler.begin(Instrument::Bitcoin);
    let fetch = tokio::spawn(async move {
        crate::exchanges::binance::rest::fetch_futures_price_klines(
            &market,
            first_time,
            first_time + MINUTE,
            &pass,
        )
        .await
        .unwrap()
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(50), received.recv())
            .await
            .is_err()
    );
    let btc = scheduler.select(Instrument::Bitcoin);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap(),
        Some(first_time)
    );
    let ena = scheduler.select(Instrument::Ethena);
    drop(btc);
    finish_first.notify_one();
    assert!(
        tokio::time::timeout(Duration::from_millis(150), received.recv())
            .await
            .is_err()
    );
    assert!(!fetch.is_finished());
    let _btc = scheduler.select(Instrument::Bitcoin);
    drop(ena);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap(),
        Some(first_time + MINUTE)
    );
    let candles = tokio::time::timeout(Duration::from_secs(2), fetch)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(candles.len(), 2);
    server.abort();
}

#[tokio::test]
async fn collection_session_keeps_saved_state_but_resets_live_observations_and_jobs() {
    use crate::domain::Venue;
    use std::sync::atomic::Ordering;
    let directory = tempfile::tempdir().unwrap();
    let app = app(directory.path());
    let market = app.market_context(&TaskSupervisor::new());
    let previous = market.collection_session(&TaskSupervisor::new());
    let now = current_unix_time();
    previous
        .session
        .market_aggregator
        .lock()
        .await
        .update_open_interest(Venue::Binance, 100.0, now);
    previous
        .session
        .last_open_interest_ts
        .store(now, Ordering::Relaxed);
    previous
        .session
        .daily_reconciliation_task_started
        .store(true, Ordering::Relaxed);
    let next_tasks = TaskSupervisor::new();
    let next = market.collection_session(&next_tasks);
    assert!(Arc::ptr_eq(&previous.state.builder, &next.state.builder));
    assert!(Arc::ptr_eq(&previous.state.buffer, &next.state.buffer));
    assert!(Arc::ptr_eq(&previous.state.storage, &next.state.storage));
    assert!(Arc::ptr_eq(
        &previous.state.last_daily_backfill,
        &next.state.last_daily_backfill
    ));
    assert!(!Arc::ptr_eq(
        &previous.session.market_aggregator,
        &next.session.market_aggregator
    ));
    assert!(next
        .session
        .market_aggregator
        .lock()
        .await
        .venue_health(now)
        .iter()
        .all(|venue| !venue.open_interest_fresh));
    assert_eq!(
        next.session.last_open_interest_ts.load(Ordering::Relaxed),
        0
    );
    assert!(!next
        .session
        .daily_reconciliation_task_started
        .load(Ordering::Relaxed));
    next_tasks.trigger();
    assert!(*next.session.shutdown_rx.borrow());
    assert!(!*market.session.shutdown_rx.borrow());
}

#[tokio::test]
async fn closed_bar_verification_journals_only_new_observations_once() {
    use crate::{
        domain::Instrument,
        history::{bootstrap::verify_closed_bar, scheduler::HistoryScheduler},
    };
    const MINUTE: u64 = 60_000;
    use axum::{routing::get, Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    const START: u64 = 1_700_000_100_000;
    let end = START + 5 * MINUTE;
    let calls = Arc::new(AtomicUsize::new(0));
    let requests = calls.clone();
    let server = Router::new().route(
        "/fapi/v1/klines",
        get(move || {
            requests.fetch_add(1, Ordering::SeqCst);
            async move {
                Json(
                    (START..end)
                        .step_by(MINUTE as usize)
                        .map(|t| {
                            serde_json::json!([
                                t,
                                "100",
                                "110",
                                "90",
                                "105",
                                "1",
                                t + MINUTE - 1,
                                "104"
                            ])
                        })
                        .collect::<Vec<_>>(),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let temp = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    config.storage.data_dir = temp.path().into();
    config.binance.api_base_url = url;
    let app = AppContext::new(config, Arc::new(MetricsCollector::new())).unwrap();
    let market = app.market_context(&TaskSupervisor::new());
    let pass = HistoryScheduler::service(vec![Instrument::Bitcoin]).begin(Instrument::Bitcoin);
    assert!(verify_closed_bar(&market, &pass, end).await.unwrap());
    let sequence = market.state.research.minutes.committed_sequence();
    assert!(sequence > 0);
    assert!(verify_closed_bar(&market, &pass, end).await.unwrap());
    assert_eq!(market.state.research.minutes.committed_sequence(), sequence);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let rows = market.state.buffer.lock().await.get_all_data();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|r| r.trade_delta.is_none()
        && r.candle_checked_at_ms > end
        && r.candle.close == 105.0));
    server.abort();
}
