//! Archive inventory is independent of the current batch and retry cooldowns.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    InitialBackfill,
    Reconciliation,
    WaitingRecentArchives,
    UpToDate,
}
impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::InitialBackfill => "initial_backfill",
            Self::Reconciliation => "reconciliation",
            Self::WaitingRecentArchives => "waiting_recent_archives",
            Self::UpToDate => "up_to_date",
        }
    }
    fn message(self) -> &'static str {
        match self {
            Self::InitialBackfill => "historical archive gaps remain; backfill in progress",
            Self::Reconciliation => {
                "archive cache populated; checking for corrections and official replacements"
            }
            Self::WaitingRecentArchives => {
                "older archive cache populated; waiting for recent archives"
            }
            Self::UpToDate => "archive cache up to date; monitoring for new hours and corrections",
        }
    }
}

#[derive(Debug, Serialize)]
struct SourceCoverage {
    source: &'static str,
    kind: &'static str,
    required_archives: usize,
    cached_archives: usize,
    incomplete_binance_oi_hours: usize,
    outstanding_gaps: usize,
    recent_gaps: usize,
    older_gaps: usize,
    oldest_gap_ms: Option<u64>,
    revalidation_due: usize,
    unresolved_refreshes: usize,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct Coverage {
    required_archives: usize,
    cached_archives: usize,
    incomplete_binance_oi_hours: usize,
    pub outstanding_gaps: usize,
    pub recent_gaps: usize,
    pub older_gaps: usize,
    oldest_gap_ms: Option<u64>,
    pub revalidation_due: usize,
    unresolved_refreshes: usize,
    sources: Vec<SourceCoverage>,
}
impl Coverage {
    pub fn inspect(
        now: u64,
        files: &BTreeMap<(u64, usize), FileSummary>,
        local_hours: &BTreeMap<u64, usize>,
        unresolved: &BTreeSet<(u64, usize)>,
    ) -> Self {
        let mut result = Self::default();
        for (index, spec) in sources().iter().copied().enumerate() {
            if spec.kind == Kind::Retired {
                continue;
            }
            let mut source = SourceCoverage {
                source: spec.exchange(),
                kind: spec.name(),
                required_archives: 0,
                cached_archives: 0,
                incomplete_binance_oi_hours: 0,
                outstanding_gaps: 0,
                recent_gaps: 0,
                older_gaps: 0,
                oldest_gap_ms: None,
                revalidation_due: 0,
                unresolved_refreshes: 0,
            };
            for hour in (source_start(now, spec.kind)..queue::end(now)).step_by(HOUR as usize) {
                if !queue::required(now, hour, spec, local_hours) {
                    continue;
                }
                source.required_archives += 1;
                if let Some(file) = files.get(&(hour, index)) {
                    source.cached_archives += 1;
                    source.incomplete_binance_oi_hours += usize::from(file.incomplete_binance_oi());
                    source.revalidation_due += usize::from(file.due(now));
                    source.unresolved_refreshes += usize::from(unresolved.contains(&(hour, index)));
                } else {
                    source.outstanding_gaps += 1;
                    source.oldest_gap_ms.get_or_insert(hour);
                    if hour >= queue::recent_start(now) {
                        source.recent_gaps += 1;
                    } else {
                        source.older_gaps += 1;
                    }
                }
            }
            result.required_archives += source.required_archives;
            result.cached_archives += source.cached_archives;
            result.incomplete_binance_oi_hours += source.incomplete_binance_oi_hours;
            result.outstanding_gaps += source.outstanding_gaps;
            result.recent_gaps += source.recent_gaps;
            result.older_gaps += source.older_gaps;
            result.revalidation_due += source.revalidation_due;
            result.unresolved_refreshes += source.unresolved_refreshes;
            result.oldest_gap_ms = result
                .oldest_gap_ms
                .into_iter()
                .chain(source.oldest_gap_ms)
                .min();
            result.sources.push(source);
        }
        result
    }
    fn phase(&self) -> Phase {
        if self.older_gaps > 0 || self.incomplete_binance_oi_hours > 0 {
            Phase::InitialBackfill
        } else if self.recent_gaps > 0 {
            Phase::WaitingRecentArchives
        } else if self.revalidation_due > 0 || self.unresolved_refreshes > 0 {
            Phase::Reconciliation
        } else {
            Phase::UpToDate
        }
    }
    fn health(&self) -> crate::health::HealthStatus {
        if self.outstanding_gaps > 0
            || self.incomplete_binance_oi_hours > 0
            || self.unresolved_refreshes > 0
        {
            crate::health::HealthStatus::Degraded
        } else {
            crate::health::HealthStatus::Healthy
        }
    }
}

/// These are batch outcomes, never a substitute for the full coverage inventory.
#[derive(Default, Serialize)]
pub(super) struct BatchStats {
    pub loaded_from_cache: usize,
    pub new_archives: usize,
    pub corrected_archives: usize,
    pub unchanged_archives: usize,
    pub missing_responses: usize,
    pub failed_requests: usize,
    pub failed_cache_writes: usize,
    pub reconstructed_rows: usize,
    pub published_rows: usize,
}
impl BatchStats {
    pub fn publication(&mut self, stats: publication::RefreshStats) {
        self.reconstructed_rows += stats.reconstructed_rows;
        self.published_rows += stats.published_rows;
    }
    pub fn validated(&mut self, existed: bool, changed: bool) {
        if !existed {
            self.new_archives += 1;
        } else if changed {
            self.corrected_archives += 1;
        } else {
            self.unchanged_archives += 1;
        }
    }
    pub fn log(&self, ctx: &MarketContext, coverage: &Coverage) {
        // Idle polls are deliberately quiet; phase transitions are logged separately.
        if self.loaded_from_cache
            + self.new_archives
            + self.corrected_archives
            + self.unchanged_archives
            + self.missing_responses
            + self.failed_requests
            + self.failed_cache_writes
            + self.reconstructed_rows
            > 0
        {
            tracing::info!(event = "history.batch_completed", symbol = %ctx.binance.symbol,
                phase = coverage.phase().name(), outstanding_gaps = coverage.outstanding_gaps,
                recent_gaps = coverage.recent_gaps, older_gaps = coverage.older_gaps,
                revalidation_due = coverage.revalidation_due,
                unresolved_refreshes = coverage.unresolved_refreshes,
                loaded_from_cache = self.loaded_from_cache, new_archives = self.new_archives,
                corrected_archives = self.corrected_archives, unchanged_archives = self.unchanged_archives,
                missing_responses = self.missing_responses, failed_requests = self.failed_requests,
                failed_cache_writes = self.failed_cache_writes,
                reconstructed_rows = self.reconstructed_rows, published_rows = self.published_rows,
                next_check_secs = 30, "history maintenance batch completed");
        }
    }
}

#[derive(Default)]
pub(super) struct Reporter {
    phase: Option<Phase>,
}
impl Reporter {
    pub fn publish(
        &mut self,
        ctx: &MarketContext,
        now: u64,
        cached_files: usize,
        coverage: &Coverage,
        batch: &BatchStats,
    ) {
        let phase = coverage.phase();
        if self.phase != Some(phase) {
            tracing::info!(event = "history.state", symbol = %ctx.binance.symbol,
                phase = phase.name(), cached_files, outstanding_gaps = coverage.outstanding_gaps,
                recent_gaps = coverage.recent_gaps, older_gaps = coverage.older_gaps,
                revalidation_due = coverage.revalidation_due,
                unresolved_refreshes = coverage.unresolved_refreshes, "{}", phase.message());
            self.phase = Some(phase);
        }
        ctx.health.update_component_with_metrics(
            "indicator_backfill",
            coverage.health(),
            Some(phase.message().into()),
            Some(serde_json::json!({
                "phase": phase, "cached_files": cached_files, "coverage": coverage,
                "batch": batch, "observed_at_ms": now,
                "range_start_ms": source_start(now, Kind::Trades), "range_end_ms": queue::end(now),
                "recent_start_ms": queue::recent_start(now),
            })),
        );
        metrics::gauge!("history_outstanding_gaps", "symbol" => ctx.binance.symbol.clone(), "age" => "recent").set(coverage.recent_gaps as f64);
        metrics::gauge!("history_outstanding_gaps", "symbol" => ctx.binance.symbol.clone(), "age" => "older").set(coverage.older_gaps as f64);
        metrics::gauge!("history_revalidation_due", "symbol" => ctx.binance.symbol.clone())
            .set(coverage.revalidation_due as f64);
        metrics::gauge!("history_unresolved_refreshes", "symbol" => ctx.binance.symbol.clone())
            .set(coverage.unresolved_refreshes as f64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: u64 = 1_790_812_800_000 + 30 * MINUTE;

    fn populated() -> BTreeMap<(u64, usize), FileSummary> {
        let mut files = BTreeMap::new();
        for (index, spec) in sources().iter().copied().enumerate() {
            if spec.kind == Kind::Retired {
                continue;
            }
            for hour in (source_start(NOW, spec.kind)..queue::end(NOW)).step_by(HOUR as usize) {
                let mut file = FileSummary {
                    version: CACHE_VERSION,
                    hour,
                    source: index,
                    unit: 1.0,
                    minutes: BTreeMap::new(),
                    observations: 0,
                    provider: if spec.hyperliquid_perp() {
                        Provider::HyperliquidCheckedArchive
                    } else {
                        Provider::CryptoHftData
                    },
                    validation: Default::default(),
                };
                if spec.venue == Venue::Binance as usize && spec.kind == Kind::Oi {
                    for time in (hour..hour + HOUR).step_by((5 * MINUTE) as usize) {
                        file.minutes.entry(time).or_default().oi = Some(Timed { time, value: 1.0 });
                    }
                }
                file.revalidate(None, NOW).unwrap();
                files.insert((hour, index), file);
            }
        }
        files
    }

    #[test]
    fn inventory_distinguishes_initial_backfill_reconciliation_and_recent_waits() {
        let local = BTreeMap::new();
        let unresolved = BTreeSet::new();
        let initial = Coverage::inspect(NOW, &BTreeMap::new(), &local, &unresolved);
        assert_eq!(initial.phase(), Phase::InitialBackfill);
        assert!(initial.older_gaps > 0);
        assert_eq!(initial.recent_gaps, 2 * 21);
        assert_eq!(initial.sources.len(), 21);

        let mut files = populated();
        let full = Coverage::inspect(NOW, &files, &local, &unresolved);
        assert_eq!(full.phase(), Phase::UpToDate);
        assert_eq!(full.outstanding_gaps, 0);
        assert_eq!(full.required_archives, files.len());
        let old = (queue::end(NOW) - 8 * HOUR, 5);
        files.get_mut(&old).unwrap().validation.checked_at_ms = NOW - HOUR;
        let due = Coverage::inspect(NOW, &files, &local, &unresolved);
        assert_eq!(due.phase(), Phase::Reconciliation);
        assert_eq!(due.revalidation_due, 1);
        assert_eq!(due.outstanding_gaps, 0);
        assert!(matches!(due.health(), crate::health::HealthStatus::Healthy));

        let recent = (queue::end(NOW) - HOUR, 5);
        files.remove(&recent);
        let waiting = Coverage::inspect(NOW, &files, &local, &unresolved);
        assert_eq!(waiting.phase(), Phase::WaitingRecentArchives);
        assert_eq!(waiting.outstanding_gaps, 1);
        assert_eq!(waiting.older_gaps, 0);
        assert_eq!(waiting.oldest_gap_ms, Some(recent.0));
        assert!(matches!(
            waiting.health(),
            crate::health::HealthStatus::Degraded
        ));

        // An empty dispatch queue during cooldown cannot certify complete coverage.
        let mut queue = queue::WorkQueue::default();
        queue.attempted(recent.0, recent.1, NOW);
        queue.attempted(old.0, old.1, NOW);
        assert_eq!(queue.next(NOW, &files, &local), None);
        assert_eq!(
            Coverage::inspect(NOW, &files, &local, &unresolved).outstanding_gaps,
            1
        );
        // Waiting becomes a historical gap as time advances, even without any requests.
        assert!(Coverage::inspect(NOW + 2 * HOUR, &files, &local, &unresolved).older_gaps > 0);
    }

    #[test]
    fn partial_binance_oi_is_retried_before_routine_refresh_until_repaired() {
        let mut files = populated();
        let hour = queue::end(NOW) - 6 * HOUR;
        let key = (hour, 2);
        let timestamp = hour + 55 * MINUTE;
        let sample = files
            .get_mut(&key)
            .unwrap()
            .minutes
            .remove(&timestamp)
            .unwrap();
        files.get_mut(&(hour, 5)).unwrap().validation.checked_at_ms = 0;
        let local = BTreeMap::new();
        let coverage = Coverage::inspect(NOW, &files, &local, &BTreeSet::new());
        assert_eq!(coverage.incomplete_binance_oi_hours, 1);
        assert_eq!(coverage.phase(), Phase::InitialBackfill);
        let mut queue = queue::WorkQueue::default();
        assert_eq!(queue.next(NOW, &files, &local), Some(key));
        queue.attempted(hour, 2, NOW);
        assert_eq!(queue.next(NOW, &files, &local), Some((hour, 5)));
        assert_eq!(queue.next(NOW + 15 * MINUTE, &files, &local), Some(key));
        files
            .get_mut(&key)
            .unwrap()
            .minutes
            .insert(timestamp, sample);
        assert_eq!(
            queue.next(NOW + 15 * MINUTE, &files, &local),
            Some((hour, 5))
        );
    }

    #[test]
    fn failed_refreshes_are_separate_from_missing_archives_and_local_coverage_agrees_with_queue() {
        let mut files = populated();
        let hour = queue::end(NOW) - HOUR;
        let unresolved = BTreeSet::from([(hour, 0)]);
        let full = Coverage::inspect(NOW, &files, &BTreeMap::new(), &unresolved);
        assert_eq!(full.outstanding_gaps, 0);
        assert_eq!(full.unresolved_refreshes, 1);
        assert_eq!(full.phase(), Phase::Reconciliation);
        assert!(matches!(
            full.health(),
            crate::health::HealthStatus::Degraded
        ));

        files.remove(&(hour, 1));
        let local = BTreeMap::from([(hour, 60)]);
        let covered = Coverage::inspect(NOW, &files, &local, &BTreeSet::new());
        assert_eq!(covered.outstanding_gaps, 0);
        assert_eq!(queue::WorkQueue::default().next(NOW, &files, &local), None);
        let incomplete = BTreeMap::from([(hour, 59)]);
        assert_eq!(
            Coverage::inspect(NOW, &files, &incomplete, &BTreeSet::new()).outstanding_gaps,
            1
        );
        assert_eq!(
            queue::WorkQueue::default().next(NOW, &files, &incomplete),
            Some((hour, 1))
        );
    }

    #[tokio::test]
    async fn health_report_separates_full_inventory_from_successful_batch_outcomes() {
        let directory = tempfile::tempdir().unwrap();
        let ctx = crate::app::test_market(directory.path());
        let mut files = populated();
        files.remove(&(queue::end(NOW) - HOUR, 5));
        let coverage = Coverage::inspect(NOW, &files, &BTreeMap::new(), &BTreeSet::new());
        let mut batch = BatchStats::default();
        batch.validated(false, true);
        batch.validated(true, true);
        batch.validated(true, false);
        Reporter::default().publish(&ctx, NOW, files.len(), &coverage, &batch);
        let health = ctx.health.get_system_health();
        let component = health
            .components
            .iter()
            .find(|component| component.name == "indicator_backfill")
            .unwrap();
        assert!(matches!(
            component.status,
            crate::health::HealthStatus::Degraded
        ));
        let metrics = component.metrics.as_ref().unwrap();
        assert_eq!(metrics["phase"], "waiting_recent_archives");
        assert_eq!(metrics["coverage"]["outstanding_gaps"], 1);
        assert_eq!(metrics["batch"]["missing_responses"], 0);
        assert_eq!(metrics["batch"]["new_archives"], 1);
        assert_eq!(metrics["batch"]["corrected_archives"], 1);
        assert_eq!(metrics["batch"]["unchanged_archives"], 1);
    }
}
