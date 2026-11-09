//! Share history capacity among service subscriptions, or the selected chart in on-demand mode.
use crate::domain::Instrument;
use std::sync::Arc;
use tokio::sync::{watch, Mutex, OwnedMutexGuard};

#[derive(Clone)]
pub(crate) struct HistoryScheduler {
    charts: watch::Sender<Vec<(Arc<()>, Instrument)>>,
    slot: Arc<Mutex<()>>,
    service: Arc<Vec<Instrument>>,
}

impl HistoryScheduler {
    pub(crate) fn new() -> Self {
        let (charts, _) = watch::channel(Vec::new());
        Self {
            charts,
            slot: Arc::new(Mutex::new(())),
            service: Arc::new(Vec::new()),
        }
    }

    pub(crate) fn service(instruments: Vec<Instrument>) -> Self {
        Self {
            service: Arc::new(instruments),
            ..Self::new()
        }
    }

    pub(crate) fn is_selected(&self, instrument: Instrument) -> bool {
        if !self.service.is_empty() {
            return self.service.contains(&instrument);
        }
        self.charts
            .borrow()
            .last()
            .is_some_and(|(_, market)| *market == instrument)
    }

    pub(crate) fn observe_selection(&self) -> SelectionObserver {
        SelectionObserver {
            charts: self.charts.subscribe(),
        }
    }

    /// A connection owns its selection until it disconnects, including across early errors.
    pub(crate) fn select(&self, instrument: Instrument) -> ChartSelection {
        let token = Arc::new(());
        self.charts.send_modify(|charts| {
            charts.push((token.clone(), instrument));
        });
        tracing::info!(
            event = "market.selected",
            symbol = instrument.symbol(),
            "market selected by chart"
        );
        ChartSelection {
            scheduler: self.clone(),
            token,
        }
    }

    pub(crate) fn begin(&self, instrument: Instrument) -> HistoryPass {
        HistoryPass {
            scheduler: self.clone(),
            instrument,
        }
    }
}

/// Observe the same chart selection used by historical downloads without taking a download slot.
pub(crate) struct SelectionObserver {
    charts: watch::Receiver<Vec<(Arc<()>, Instrument)>>,
}

impl SelectionObserver {
    pub(crate) fn selected(&mut self) -> Option<Instrument> {
        self.charts
            .borrow_and_update()
            .last()
            .map(|(_, instrument)| *instrument)
    }

    pub(crate) async fn changed(&mut self) {
        self.charts
            .changed()
            .await
            .expect("selection owner is alive");
    }
}

pub(crate) struct ChartSelection {
    scheduler: HistoryScheduler,
    token: Arc<()>,
}

impl Drop for ChartSelection {
    fn drop(&mut self) {
        self.scheduler.charts.send_modify(|charts| {
            charts.retain(|(token, _)| !Arc::ptr_eq(token, &self.token));
        });
    }
}

/// Completing, failing, or cancelling a pass never selects another market.
pub(crate) struct HistoryPass {
    scheduler: HistoryScheduler,
    instrument: Instrument,
}

impl HistoryPass {
    pub(crate) fn is_selected(&self) -> bool {
        self.scheduler.is_selected(self.instrument)
    }

    pub(crate) async fn acquire(&self) -> OwnedMutexGuard<()> {
        if !self.scheduler.service.is_empty() && self.is_selected() {
            return self.scheduler.slot.clone().lock_owned().await;
        }
        let mut charts = self.scheduler.charts.subscribe();
        loop {
            let selected = charts.borrow_and_update().last().map(|(_, market)| *market);
            if self.scheduler.service.is_empty() && selected == Some(self.instrument) {
                let slot = self.scheduler.slot.clone().lock_owned().await;
                // Selection may change while the previous request is completing.
                if charts.borrow_and_update().last().map(|(_, market)| *market)
                    == Some(self.instrument)
                {
                    return slot;
                }
            }
            // The pass owns a sender, so the channel cannot close while it waits.
            charts.changed().await.expect("history scheduler is alive");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use Instrument::{Bitcoin, Ethena};

    #[tokio::test]
    async fn service_subscriptions_ignore_chart_selection_and_disconnects() {
        let scheduler = HistoryScheduler::service(vec![Bitcoin]);
        let btc = scheduler.begin(Bitcoin);
        let ena = scheduler.begin(Ethena);
        assert!(btc.is_selected());
        let chart = scheduler.select(Ethena);
        drop(btc.acquire().await);
        assert!(!ena.is_selected());
        blocked(&ena).await;
        drop(chart);
        drop(btc.acquire().await);
        assert!(btc.is_selected());
    }

    async fn blocked(pass: &HistoryPass) {
        assert!(
            tokio::time::timeout(Duration::from_millis(20), pass.acquire())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn no_history_before_a_chart_connects_or_after_it_disconnects() {
        let scheduler = HistoryScheduler::new();
        let btc = scheduler.begin(Bitcoin);
        let ena = scheduler.begin(Ethena);
        blocked(&btc).await;
        blocked(&ena).await;
        let chart = scheduler.select(Ethena);
        drop(ena.acquire().await);
        blocked(&btc).await;
        drop(chart);
        blocked(&ena).await;
        blocked(&btc).await;
    }

    #[tokio::test]
    async fn completion_and_retries_never_start_an_unselected_market() {
        for selected in [Bitcoin, Ethena] {
            let scheduler = HistoryScheduler::new();
            let _chart = scheduler.select(selected);
            let other = scheduler.begin(if selected == Bitcoin { Ethena } else { Bitcoin });
            let pass = scheduler.begin(selected);
            drop(pass.acquire().await);
            drop(pass);
            blocked(&other).await;
            let retry = scheduler.begin(selected);
            drop(retry.acquire().await);
            blocked(&other).await;
        }
    }

    #[tokio::test]
    async fn switching_waits_for_in_flight_request_and_resumes_only_selected_market() {
        let scheduler = HistoryScheduler::new();
        let btc = scheduler.begin(Bitcoin);
        let ena = scheduler.begin(Ethena);
        let old_chart = scheduler.select(Bitcoin);
        let in_flight = btc.acquire().await;
        let new_chart = scheduler.select(Ethena);
        drop(old_chart); // A delayed close must not clear the new selection.
        blocked(&ena).await;
        drop(in_flight);
        drop(ena.acquire().await);
        blocked(&btc).await;
        let _returned_chart = scheduler.select(Bitcoin);
        drop(new_chart);
        drop(btc.acquire().await);
        blocked(&ena).await;
    }

    #[tokio::test]
    async fn closing_latest_tab_returns_to_another_open_chart_only() {
        let scheduler = HistoryScheduler::new();
        let btc = scheduler.begin(Bitcoin);
        let ena = scheduler.begin(Ethena);
        let first = scheduler.select(Bitcoin);
        let second = scheduler.select(Bitcoin);
        drop(first);
        drop(btc.acquire().await);
        let latest = scheduler.select(Ethena);
        drop(ena.acquire().await);
        drop(latest);
        drop(btc.acquire().await);
        blocked(&ena).await;
        drop(second);
        blocked(&btc).await;
    }

    #[tokio::test]
    async fn cancelling_work_does_not_start_another_market() {
        let scheduler = HistoryScheduler::new();
        let _chart = scheduler.select(Bitcoin);
        let btc = scheduler.begin(Bitcoin);
        let ena = scheduler.begin(Ethena);
        let (ready, started) = tokio::sync::oneshot::channel();
        let active = tokio::spawn(async move {
            let _slot = btc.acquire().await;
            ready.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        started.await.unwrap();
        active.abort();
        assert!(active.await.unwrap_err().is_cancelled());
        blocked(&ena).await;
        drop(scheduler.begin(Bitcoin).acquire().await);
    }
}
