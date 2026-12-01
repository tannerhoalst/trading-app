//! Batched reconstruction with dependency-aware ranges and changed-row chart updates.
use super::*;
use std::{ops::Range, time::Instant};

const PUBLISH_INTERVAL: Duration = Duration::from_secs(30);
// Funding carries at most ten minutes; OI five and price one. Seed one extra minute.
const CONTEXT: u64 = 11 * MINUTE;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct RefreshStats {
    pub reconstructed_rows: usize,
    pub published_rows: usize,
}

pub(super) struct Publication {
    pending: Vec<Range<u64>>,
    funding_dirty: bool,
    last: Instant,
    retained: Option<Range<u64>>,
    intervals: reconstruct::FundingIntervals,
    profile_window: Option<(u64, Option<u64>, Option<u64>)>,
    moments: BTreeMap<u64, HistoricalMoment>,
}
impl Publication {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            funding_dirty: true,
            profile_window: None,
            last: Instant::now(),
            retained: None,
            intervals: Default::default(),
            moments: BTreeMap::new(),
        }
    }
    pub fn changed(&mut self, hour: u64, source: Source) {
        self.funding_dirty |= source.kind == Kind::Funding && source.venue < 3;
        self.changed_range(hour..hour + HOUR + CONTEXT);
    }
    fn changed_range(&mut self, changed: Range<u64>) {
        self.pending.push(changed);
    }
    /// Discover new cache files and retire inputs using the same invalidation path
    /// as downloaded corrections. Identical scans do not dirty the publication.
    pub fn apply_cache_scan(
        &mut self,
        files: &mut BTreeMap<(u64, usize), FileSummary>,
        cached: BTreeMap<(u64, usize), FileSummary>,
        now: u64,
    ) -> usize {
        let specs = sources();
        let retained = |hour: u64, index: usize| {
            specs[index].kind != Kind::Retired
                && hour >= source_start(now, specs[index].kind)
                && hour < queue::end(now)
        };
        files.retain(|&(hour, index), _| {
            let keep = retained(hour, index);
            if !keep {
                self.changed(hour, specs[index]);
            }
            keep
        });
        let mut loaded = 0;
        for ((hour, index), file) in cached {
            if retained(hour, index) {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    files.entry((hour, index))
                {
                    entry.insert(file);
                    self.changed(hour, specs[index]);
                    loaded += 1;
                }
            }
        }
        loaded
    }
    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn due(&self) -> bool {
        self.pending() && self.last.elapsed() >= PUBLISH_INTERVAL
    }

    pub async fn refresh(
        &mut self,
        ctx: &MarketContext,
        files: &mut BTreeMap<(u64, usize), FileSummary>,
        retained: Range<u64>,
    ) -> RefreshStats {
        self.refresh_at(
            ctx,
            files,
            retained,
            crate::domain::time::UnixMillis(crate::domain::time::current_unix_time()),
        )
        .await
    }

    pub(super) async fn refresh_at(
        &mut self,
        ctx: &MarketContext,
        files: &mut BTreeMap<(u64, usize), FileSummary>,
        retained: Range<u64>,
        now: crate::domain::time::UnixMillis,
    ) -> RefreshStats {
        let started = Instant::now();
        let initialized = self.retained.is_some();
        if let Some(previous) = self.retained.clone() {
            // Newly eligible minutes can inherit bounded carry-forward values.
            // Advancing the window alone never requires rebuilding its entire history.
            if retained.end > previous.end {
                self.changed_range(previous.end..retained.end);
            }
            if retained.start < previous.start {
                self.changed_range(retained.start..previous.start.saturating_add(CONTEXT));
            }
        }
        while self
            .moments
            .first_key_value()
            .is_some_and(|(&t, _)| t < retained.start)
        {
            self.moments.pop_first();
        }
        while self
            .moments
            .last_key_value()
            .is_some_and(|(&t, _)| t >= retained.end)
        {
            self.moments.pop_last();
        }
        if initialized && !self.pending() {
            self.refresh_profile(ctx, now.0, &[]).await;
            self.retained = Some(retained);
            metrics::counter!("history_reconstruction_skipped_total", "symbol" => ctx.binance.symbol.clone()).increment(1);
            return RefreshStats::default();
        }
        let old_intervals = std::mem::take(&mut self.intervals);
        let funding_dirty = std::mem::take(&mut self.funding_dirty);
        let mut requested = std::mem::take(&mut self.pending);
        let buffer = ctx.state.buffer.clone();
        let owned_files = std::mem::take(files);
        let range = retained.clone();
        let result = tokio::task::spawn_blocking(move || {
            let intervals = if funding_dirty {
                let updated = reconstruct::funding_intervals(&owned_files);
                for venue in 0..3 {
                    for (old, new) in [(&old_intervals, &updated), (&updated, &old_intervals)] {
                        for (settlement, hours) in &old.hours[venue] {
                            if Some(hours) != new.hours[venue].get(settlement) {
                                if let Some(&(first, last)) = old.uses[venue].get(settlement) {
                                    requested.push(first..last + CONTEXT);
                                }
                            }
                        }
                    }
                }
                updated
            } else {
                old_intervals
            };
            if !initialized {
                requested.push(range.clone());
            }
            let ranges = coalesce(requested, &range);
            let mut enriched = Vec::new();
            let mut moments = Vec::new();
            let mut reconstructed_rows = 0;
            for affected in &ranges {
                let seed = affected.start.saturating_sub(CONTEXT).max(range.start);
                let mut rows: BTreeMap<_, _> = buffer
                    .blocking_lock()
                    .range(seed / 1000..affected.end / 1000)
                    .into_iter()
                    .map(|row| (row.candle_open_time_secs, row))
                    .collect();
                // Official candles also recover from a failed initial price bootstrap.
                for (_, file) in owned_files
                    .range((seed / HOUR * HOUR, 0)..(affected.end, 0))
                    .filter(|(_, file)| file.source == 0)
                {
                    for (&time, minute) in file.minutes.range(seed..affected.end) {
                        if let Some(candle) = &minute.candle {
                            let row = rows.entry(time / 1_000).or_insert_with(|| TotalData {
                                oi_five_minute: None,
                                perp_bands: None,
                                candle_checked_at_ms: 0,
                                revisions: Default::default(),
                                candle_open_time_secs: time / 1_000,
                                current_time_ms: time + MINUTE - 1,
                                candle: candle.clone(),
                                open_interest: 0.0,
                                open_interest_ohlc: None,
                                trade_delta: None,
                                cumulative_perp_volume_delta: 0.0,
                                cumulative_spot_volume_delta: 0.0,
                                funding: Default::default(),
                                provenance: DataProvenance {
                                    candle: MetricSource::FuturesKline,
                                    ..Default::default()
                                },
                            });
                            row.candle_checked_at_ms = file.validation.checked_at_ms;
                            row.candle = candle.clone();
                            row.provenance.candle = MetricSource::FuturesKline;
                        }
                    }
                }
                let rows: Vec<_> = rows.into_values().collect();
                reconstructed_rows += rows.len();
                let (batch, observations) = reconstruct::reconstruct_with_intervals(
                    &rows,
                    &owned_files,
                    seed,
                    affected.end,
                    &intervals.hours,
                );
                enriched.extend(
                    batch
                        .into_iter()
                        .filter(|r| r.candle_open_time_secs * 1000 >= affected.start),
                );
                moments.extend(
                    observations
                        .into_iter()
                        .filter(|m| m.time >= affected.start),
                );
            }
            (
                owned_files,
                intervals,
                ranges,
                enriched,
                moments,
                reconstructed_rows,
            )
        })
        .await
        .expect("history reconstruction worker failed");
        let (restored_files, intervals, ranges, enriched, moments, reconstructed_rows) = result;
        *files = restored_files;
        self.intervals = intervals;
        self.retained = Some(retained);
        let inputs: BTreeMap<_, _> = moments.into_iter().map(|m| (m.time, m)).collect();
        let mut modified = Vec::new();
        for affected in &ranges {
            let removed: Vec<_> = self
                .moments
                .range(affected.clone())
                .filter(|(time, _)| !inputs.contains_key(time))
                .map(|(&time, _)| time)
                .collect();
            for time in removed {
                self.moments.remove(&time);
                modified.push(time);
            }
        }
        for (time, moment) in inputs {
            if self.moments.get(&time) != Some(&moment) {
                self.moments.insert(time, moment);
                modified.push(time);
            }
        }
        let _publication = ctx.state.research.publication.lock().await;
        let changed = {
            let mut buffer = ctx.state.buffer.lock().await;
            let read_ranges = |buffer: &crate::storage::minute_buffer::MinuteHistory| {
                ranges
                    .iter()
                    .flat_map(|r| buffer.range(r.start / 1000..r.end / 1000))
                    .collect::<Vec<_>>()
            };
            let before: BTreeMap<_, _> = read_ranges(&buffer)
                .iter()
                .map(|r| (r.candle_open_time_secs, ChartMinute::from(r)))
                .collect();
            buffer.merge_archive(enriched);
            read_ranges(&buffer)
                .into_iter()
                .filter(|row| {
                    before.get(&row.candle_open_time_secs) != Some(&ChartMinute::from(row))
                })
                .collect::<Vec<_>>()
        };
        if crate::research::commit(ctx, &changed, "archive_reconciliation")
            .await
            .is_none()
        {
            return RefreshStats {
                reconstructed_rows,
                published_rows: 0,
            };
        }
        let changed_rows = changed.len();
        self.refresh_profile(ctx, now.0, &modified).await;
        let mut bytes = 0;
        if !changed.is_empty() {
            // Historical messages merge by minute on the client, so unchanged rows need not travel.
            match serde_json::to_string(&HistoricalPayload::new(changed)) {
                Ok(json) => {
                    bytes = json.len();
                    let _ = ctx.publisher.live_tx.send(json);
                }
                Err(error) => tracing::error!(%error, "cannot serialize historical patch"),
            }
        }
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        metrics::histogram!("history_reconstruction_ms", "symbol" => ctx.binance.symbol.clone())
            .record(elapsed_ms);
        metrics::counter!("history_reconstructed_rows_total", "symbol" => ctx.binance.symbol.clone()).increment(reconstructed_rows as u64);
        metrics::counter!("history_published_rows_total", "symbol" => ctx.binance.symbol.clone())
            .increment(changed_rows as u64);
        metrics::counter!("history_published_bytes_total", "symbol" => ctx.binance.symbol.clone())
            .increment(bytes as u64);
        tracing::debug!(event = "history.published", symbol = %ctx.binance.symbol, elapsed_ms, reconstructed_rows, changed_rows, bytes,
            range_count = ranges.len(), "historical chart changes published");
        self.last = Instant::now();
        RefreshStats {
            reconstructed_rows,
            published_rows: changed_rows,
        }
    }
    async fn refresh_profile(&mut self, ctx: &MarketContext, now: u64, modified: &[u64]) {
        let mut profile = ctx.state.open_interest_profile.lock().await;
        let (session, cutoff) = profile.historical_bounds(now);
        let bounds = session..cutoff.max(session);
        let eligible = self.moments.range(bounds.clone());
        let first = eligible.clone().next().map(|(&t, _)| t);
        let last = eligible.clone().next_back().map(|(&t, _)| t);
        let window = (session, first, last);
        if self.profile_window == Some(window) && !modified.iter().any(|t| bounds.contains(t)) {
            return;
        }
        profile.replace_historical_minutes(&eligible.map(|(_, m)| *m).collect::<Vec<_>>(), now);
        self.profile_window = Some(window);
        let snapshot = profile.snapshot();
        drop(profile);
        ctx.publisher.send(
            &crate::api::protocol::WebSocketMessage::OpenInterestProfileUpdate {
                profile: snapshot,
            },
        );
    }
}

fn coalesce(mut ranges: Vec<Range<u64>>, retained: &Range<u64>) -> Vec<Range<u64>> {
    ranges.sort_unstable_by_key(|r| r.start);
    let mut merged: Vec<Range<u64>> = Vec::new();
    for range in ranges {
        let range = range.start.max(retained.start)..range.end.min(retained.end);
        if range.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut().filter(|r| r.end >= range.start) {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_batches_changes_and_keeps_carry_forward_context() {
        let mut publication = Publication::new();
        publication.changed(3 * HOUR, sources()[0]);
        publication.changed(HOUR, sources()[0]);
        assert_eq!(
            coalesce(publication.pending.clone(), &(0..5 * HOUR)),
            vec![HOUR..2 * HOUR + CONTEXT, 3 * HOUR..4 * HOUR + CONTEXT]
        );
        assert!(!publication.due());
        publication.last -= PUBLISH_INTERVAL;
        assert!(publication.due());
    }
}
