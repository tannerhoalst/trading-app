//! Explicit service subscriptions or opt-in chart-driven collection.
use super::{
    lifecycle::{wait_for_shutdown, TaskSupervisor},
    market::MarketContext,
};
use crate::{domain::Instrument, history::scheduler::HistoryScheduler};
use std::sync::Arc;

pub(super) async fn run(
    markets: super::registry::MarketRegistry,
    selection: HistoryScheduler,
    owner: TaskSupervisor,
    config: crate::config::CollectionConfig,
) {
    if config.mode == crate::config::CollectionMode::Service {
        run_service(markets, owner, config.instruments).await;
        return;
    }
    run_selected(
        selection,
        owner,
        |instrument, tasks| {
            let markets = markets.clone();
            let children = tasks.clone();
            tasks.service("selected-market startup", async move {
                let market = markets.wait_market(instrument.symbol()).await;
                let session = Arc::new(market.collection_session(&children));
                session.health.update_component(
                    "collection",
                    crate::health::HealthStatus::Healthy,
                    Some("selected chart; live feeds starting".into()),
                );
                if session.state.orderbook.config.enabled && session.binance.symbol == "BTCUSDT" {
                    children.graceful_service(
                        "order book",
                        session.state.orderbook.clone().run(children.subscribe()),
                    );
                }
                children.service(
                    "Binance streams",
                    crate::exchanges::binance::start_binance_stream(session.clone()),
                );
                children.service(
                    "aggregate streams",
                    crate::ingestion::live::start_aggregate_streams(session),
                );
                wait_for_shutdown(&mut children.subscribe()).await;
            });
        },
        |instrument| {
            let market = markets.market(instrument.symbol());
            async move {
                if let Some(market) = market {
                    let now = crate::domain::time::current_unix_time();
                    {
                        let mut builder = market.state.builder.lock().await;
                        for venue in crate::domain::Venue::ALL {
                            for kind in [
                                crate::domain::MarketKind::Spot,
                                crate::domain::MarketKind::Perpetual,
                            ] {
                                builder.feeds.disconnected(venue, kind, now);
                            }
                        }
                    }
                    crate::ingestion::live::publish_trade_minutes(&market, now).await;
                    mark_idle(&market);
                }
            }
        },
    )
    .await;
}

async fn run_service(
    markets: super::registry::MarketRegistry,
    owner: TaskSupervisor,
    instruments: Vec<Instrument>,
) {
    let mut sessions = Vec::new();
    for instrument in instruments {
        if let Err(error) = markets.open_chart(instrument.symbol()).await {
            tracing::error!(%error, "cannot initialize service subscription");
            owner.fail();
            break;
        }
        let market = markets
            .market(instrument.symbol())
            .expect("initialized market");
        let tasks = TaskSupervisor::new();
        let session = Arc::new(market.collection_session(&tasks));
        if session.state.orderbook.config.enabled && session.binance.symbol == "BTCUSDT" {
            tasks.graceful_service(
                "order book",
                session.state.orderbook.clone().run(tasks.subscribe()),
            );
        }
        tasks.service(
            "Binance streams",
            crate::exchanges::binance::start_binance_stream(session.clone()),
        );
        tasks.service(
            "aggregate streams",
            crate::ingestion::live::start_aggregate_streams(session),
        );
        market.health.update_component(
            "collection",
            crate::health::HealthStatus::Healthy,
            Some("service subscription active".into()),
        );
        let failure = tasks.clone();
        let application = owner.clone();
        owner.spawn("service subscription supervision", async move {
            wait_for_shutdown(&mut failure.subscribe()).await;
            if failure.failed() {
                application.fail();
            }
        });
        sessions.push((instrument, tasks, market));
    }
    wait_for_shutdown(&mut owner.subscribe()).await;
    for (instrument, tasks, market) in sessions {
        if !stop_session(instrument, &tasks).await {
            owner.incomplete_shutdown();
        }
        crate::ingestion::live::publish_trade_minutes(
            &market,
            crate::domain::time::current_unix_time(),
        )
        .await;
    }
}

fn mark_idle(market: &MarketContext) {
    market.metrics.set_connection_count(0.0);
    market.health.update_component(
        "collection",
        crate::health::HealthStatus::Healthy,
        Some("paused; chart not selected".into()),
    );
    // Deliberately paused feeds must not keep reporting a previous stale-data warning.
    for venue in crate::domain::Venue::ALL {
        for component in ["market", "funding"] {
            if component == "funding" && venue == crate::domain::Venue::Coinbase {
                continue;
            }
            market.health.update_component(
                format!("{component}_{}", venue.as_str()),
                crate::health::HealthStatus::Healthy,
                Some("paused; chart not selected".into()),
            );
        }
        if venue == crate::domain::Venue::Coinbase {
            continue;
        }
        metrics::gauge!("aggregate_open_interest_fresh", "symbol" => market.binance.symbol.clone(), "venue" => venue.as_str()).set(0.0);
    }
    for leg in ["perpetual", "open_interest"] {
        metrics::gauge!("aggregate_venue_coverage", "symbol" => market.binance.symbol.clone(), "leg" => leg).set(0.0);
    }
}

async fn run_selected<F: std::future::Future<Output = ()>>(
    selection: HistoryScheduler,
    owner: TaskSupervisor,
    mut start: impl FnMut(Instrument, &TaskSupervisor),
    mut stopped: impl FnMut(Instrument) -> F,
) {
    let mut charts = selection.observe_selection();
    let mut shutdown = owner.subscribe();
    let mut active: Option<(Instrument, TaskSupervisor)> = None;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let requested = charts.selected();
        if active.as_ref().map(|(instrument, _)| *instrument) != requested {
            if let Some((instrument, tasks)) = active.take() {
                if !stop_session(instrument, &tasks).await {
                    owner.incomplete_shutdown();
                }
                stopped(instrument).await;
                if tasks.failed() {
                    owner.fail();
                }
            }
            if *shutdown.borrow() {
                break;
            }
            // Selection can change again while a writer finishes its current operation.
            if let Some(instrument) = charts.selected() {
                let tasks = TaskSupervisor::new();
                tracing::info!(
                    event = "collection.started",
                    symbol = instrument.symbol(),
                    "live collection starting"
                );
                start(instrument, &tasks);
                active = Some((instrument, tasks));
            }
        }
        let mut session_shutdown = active.as_ref().map(|(_, tasks)| tasks.subscribe());
        tokio::select! {
            biased;
            () = wait_for_shutdown(&mut shutdown) => break,
            () = async {
                if let Some(receiver) = session_shutdown.as_mut() {
                    wait_for_shutdown(receiver).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                owner.fail();
                break;
            }
            () = charts.changed() => {}
        }
    }
    if let Some((instrument, tasks)) = active {
        if !stop_session(instrument, &tasks).await {
            owner.incomplete_shutdown();
        }
        stopped(instrument).await;
        if tasks.failed() {
            owner.fail();
        }
    }
}

async fn stop_session(instrument: Instrument, tasks: &TaskSupervisor) -> bool {
    tasks.trigger();
    // Cancels sockets/REST work and joins every child, including pipeline writers.
    if let Err(error) = tasks.join().await {
        tracing::error!(%error, "market session did not drain");
        return false;
    }
    tracing::info!(
        event = "collection.stopped",
        symbol = instrument.symbol(),
        "live collection stopped"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    use tokio::sync::{mpsc, Notify};
    use Instrument::{Bitcoin, Ethena};

    #[derive(Debug, PartialEq)]
    enum Event {
        Started(Instrument),
        Stopped(Instrument),
    }

    async fn next(events: &mut mpsc::UnboundedReceiver<Event>, expected: Event) {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap(),
            Some(expected)
        );
    }

    async fn quiet(events: &mut mpsc::UnboundedReceiver<Event>) {
        assert!(
            tokio::time::timeout(Duration::from_millis(25), events.recv())
                .await
                .is_err()
        );
    }

    struct Worker(Arc<AtomicUsize>);
    impl Drop for Worker {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn collection_follows_selection_and_joins_all_children_before_switching() {
        let selection = HistoryScheduler::new();
        let owner = TaskSupervisor::new();
        let workers = Arc::new(AtomicUsize::new(0));
        let (tx, mut events) = mpsc::unbounded_channel();
        let started = tx.clone();
        let stopped = tx;
        let active_workers = workers.clone();
        let finished_workers = workers.clone();
        let task = tokio::spawn(run_selected(
            selection.clone(),
            owner.clone(),
            move |instrument, tasks| {
                assert_eq!(
                    active_workers.load(Ordering::SeqCst),
                    0,
                    "old session must finish before a new one starts"
                );
                // Mirrors nested connector services and a writer that completes after shutdown.
                let guard = Worker(active_workers.clone());
                active_workers.fetch_add(1, Ordering::SeqCst);
                let children = tasks.clone();
                tasks.service("connector", async move {
                    children.service("socket", async move {
                        let _guard = guard;
                        std::future::pending::<()>().await;
                    });
                    std::future::pending::<()>().await;
                });
                let mut shutdown = tasks.subscribe();
                let guard = Worker(active_workers.clone());
                active_workers.fetch_add(1, Ordering::SeqCst);
                tasks.graceful_service("writer", async move {
                    let _guard = guard;
                    wait_for_shutdown(&mut shutdown).await;
                    tokio::time::sleep(Duration::from_millis(10)).await;
                });
                started.send(Event::Started(instrument)).unwrap();
            },
            move |instrument| {
                assert_eq!(finished_workers.load(Ordering::SeqCst), 0);
                stopped.send(Event::Stopped(instrument)).unwrap();
                async {}
            },
        ));
        quiet(&mut events).await; // No sockets/pollers before a chart opens.
        let btc = selection.select(Bitcoin);
        next(&mut events, Event::Started(Bitcoin)).await;
        let second_btc = selection.select(Bitcoin);
        quiet(&mut events).await; // Another client for the same pair does not duplicate feeds.
        let ena = selection.select(Ethena);
        next(&mut events, Event::Stopped(Bitcoin)).await;
        next(&mut events, Event::Started(Ethena)).await;
        drop(btc); // Delayed close of an old socket must not stop the new chart.
        quiet(&mut events).await;
        drop(ena);
        next(&mut events, Event::Stopped(Ethena)).await;
        next(&mut events, Event::Started(Bitcoin)).await;
        drop(second_btc);
        next(&mut events, Event::Stopped(Bitcoin)).await;
        quiet(&mut events).await;
        assert_eq!(workers.load(Ordering::SeqCst), 0);
        owner.trigger();
        task.await.unwrap();
        assert!(!owner.failed());
    }

    #[tokio::test]
    async fn rapid_switch_skips_a_chart_closed_while_the_previous_writer_finishes() {
        let selection = HistoryScheduler::new();
        let owner = TaskSupervisor::new();
        let (tx, mut events) = mpsc::unbounded_channel();
        let started = tx.clone();
        let releasing = Arc::new(Notify::new());
        let closing = Arc::new(Notify::new());
        let release = releasing.clone();
        let close = closing.clone();
        let task = tokio::spawn(run_selected(
            selection.clone(),
            owner.clone(),
            move |instrument, tasks| {
                started.send(Event::Started(instrument)).unwrap();
                let mut shutdown = tasks.subscribe();
                let release = release.clone();
                let close = close.clone();
                tasks.graceful_service("slow writer", async move {
                    wait_for_shutdown(&mut shutdown).await;
                    close.notify_one();
                    release.notified().await;
                });
            },
            move |instrument| {
                tx.send(Event::Stopped(instrument)).unwrap();
                async {}
            },
        ));
        let btc = selection.select(Bitcoin);
        next(&mut events, Event::Started(Bitcoin)).await;
        let ena = selection.select(Ethena);
        tokio::time::timeout(Duration::from_secs(2), closing.notified())
            .await
            .unwrap();
        drop(btc);
        drop(ena);
        releasing.notify_one();
        next(&mut events, Event::Stopped(Bitcoin)).await;
        quiet(&mut events).await; // ENA never gets a collection session.
        owner.trigger();
        task.await.unwrap();
        assert!(!owner.failed());
    }

    #[tokio::test]
    async fn child_failure_stops_collection_and_propagates_to_the_application() {
        let selection = HistoryScheduler::new();
        let _chart = selection.select(Bitcoin);
        let owner = TaskSupervisor::new();
        tokio::time::timeout(
            Duration::from_secs(2),
            run_selected(
                selection,
                owner.clone(),
                |_, tasks| {
                    tasks.service("failed exchange worker", async { panic!("test failure") });
                },
                |_| async {},
            ),
        )
        .await
        .unwrap();
        assert!(owner.failed());
    }

    #[tokio::test]
    async fn application_shutdown_joins_the_active_session() {
        let selection = HistoryScheduler::new();
        let _chart = selection.select(Ethena);
        let owner = TaskSupervisor::new();
        let (tx, mut events) = mpsc::unbounded_channel();
        let started = tx.clone();
        let task = tokio::spawn(run_selected(
            selection,
            owner.clone(),
            move |instrument, tasks| {
                tasks.service("poller", std::future::pending());
                started.send(Event::Started(instrument)).unwrap();
            },
            move |instrument| {
                tx.send(Event::Stopped(instrument)).unwrap();
                async {}
            },
        ));
        next(&mut events, Event::Started(Ethena)).await;
        owner.trigger();
        next(&mut events, Event::Stopped(Ethena)).await;
        task.await.unwrap();
        assert!(!owner.failed());
    }
}
