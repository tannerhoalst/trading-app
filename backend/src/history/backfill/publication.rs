//! Batched reconstruction with dependency-aware ranges and changed-row chart updates.
use super::*;
use std::{ops::Range, time::Instant};

const PUBLISH_INTERVAL: Duration = Duration::from_secs(30);
// Funding carries at most ten minutes; OI five and price one. Seed one extra minute.
const CONTEXT: u64 = 11 * MINUTE;

pub(super) struct Publication {
    pending: Option<Range<u64>>,
    last: Instant,
    initialized: bool,
    intervals: [BTreeMap<u64, f64>; 4],
    moments: BTreeMap<u64, HistoricalMoment>,
}
impl Publication {
    pub fn new() -> Self {
        Self {
            pending: None,
            last: Instant::now(),
            initialized: false,
            intervals: Default::default(),
            moments: BTreeMap::new(),
        }
    }
    pub fn changed(&mut self, hour: u64) {
        let range = self.pending.get_or_insert(hour..hour + HOUR + CONTEXT);
        range.start = range.start.min(hour);
        range.end = range.end.max(hour + HOUR + CONTEXT);
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn due(&self) -> bool {
        self.pending() && self.last.elapsed() >= PUBLISH_INTERVAL
    }

    pub async fn refresh(
        &mut self,
        ctx: &MarketContext,
        files: &mut BTreeMap<(u64, usize), FileSummary>,
        retained: Range<u64>,
    ) {
        self.refresh_at(
            ctx,
            files,
            retained,
            crate::domain::time::UnixMillis(crate::domain::time::current_unix_time()),
        )
        .await;
    }

    pub(super) async fn refresh_at(
        &mut self,
        ctx: &MarketContext,
        files: &mut BTreeMap<(u64, usize), FileSummary>,
        retained: Range<u64>,
        now: crate::domain::time::UnixMillis,
    ) {
        let started = Instant::now();
        let old_intervals = self.intervals.clone();
        let initialized = self.initialized;
        // Periodic cache scans may discover externally added files, so scan refreshes are full.
        let requested = self.pending.take().unwrap_or_else(|| retained.clone());
        let existing = ctx.state.buffer.lock().await.get_all_data();
        let owned_files = std::mem::take(files);
        let range = retained.clone();
        let result = tokio::task::spawn_blocking(move || {
            let intervals = reconstruct::funding_intervals(&owned_files);
            let affected = if !initialized || intervals != old_intervals {
                range.clone()
            } else {
                requested.start.max(range.start)..requested.end.min(range.end)
            };
            let seed = affected.start.saturating_sub(CONTEXT).max(range.start);
            let before: BTreeMap<_, _> = existing
                .iter()
                .filter(|row| {
                    (affected.start..affected.end).contains(&(row.candle_open_time_secs * 1_000))
                })
                .map(|row| (row.candle_open_time_secs, ChartMinute::from(row)))
                .collect();
            let mut rows: BTreeMap<_, _> = existing
                .into_iter()
                .filter(|row| (seed..affected.end).contains(&(row.candle_open_time_secs * 1_000)))
                .map(|row| (row.candle_open_time_secs, row))
                .collect();
            // Official candles also recover from a failed initial price bootstrap.
            for file in owned_files.values().filter(|file| file.source == 0) {
                for (&time, minute) in file.minutes.range(seed..affected.end) {
                    if let Some(candle) = &minute.candle {
                        let row = rows.entry(time / 1_000).or_insert_with(|| TotalData {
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
            let reconstructed_rows = rows.len();
            let (mut enriched, mut moments) = reconstruct::reconstruct_with_intervals(
                &rows,
                &owned_files,
                seed,
                affected.end,
                &intervals,
            );
            enriched.retain(|row| row.candle_open_time_secs * 1_000 >= affected.start);
            moments.retain(|moment| moment.time >= affected.start);
            (
                owned_files,
                intervals,
                affected,
                before,
                enriched,
                moments,
                reconstructed_rows,
            )
        })
        .await
        .expect("history reconstruction worker failed");
        let (restored_files, intervals, affected, before, enriched, moments, reconstructed_rows) =
            result;
        *files = restored_files;
        self.intervals = intervals;
        self.initialized = true;
        self.moments
            .retain(|time, _| retained.contains(time) && !affected.contains(time));
        self.moments
            .extend(moments.into_iter().map(|moment| (moment.time, moment)));
        let _publication = ctx.state.research.publication.lock().await;
        let changed = {
            let mut buffer = ctx.state.buffer.lock().await;
            // Merge against current live state, not the earlier reconstruction snapshot.
            buffer.merge_archive(enriched);
            buffer
                .range(affected.start / 1_000..affected.end / 1_000)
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
            return;
        }
        let changed_rows = changed.len();
        let profile = {
            let mut profile = ctx.state.open_interest_profile.lock().await;
            profile.replace_historical_minutes(
                &self.moments.values().cloned().collect::<Vec<_>>(),
                now.0,
            );
            profile.snapshot()
        };
        ctx.publisher
            .send(&crate::api::protocol::WebSocketMessage::OpenInterestProfileUpdate { profile });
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
            from_ms = affected.start, to_ms = affected.end, "historical chart changes published");
        ctx.health.update_component_with_metrics("indicator_backfill", crate::health::HealthStatus::Degraded,
            Some("backfill running; available history published".into()),
            Some(serde_json::json!({"cached_files": files.len(), "reconstructed_rows": reconstructed_rows, "changed_rows": changed_rows,
                "elapsed_ms": elapsed_ms, "range_start_ms": retained.start, "range_end_ms": retained.end})));
        self.last = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_batches_changes_and_keeps_carry_forward_context() {
        let mut publication = Publication::new();
        publication.changed(3 * HOUR);
        publication.changed(HOUR);
        assert_eq!(publication.pending, Some(HOUR..4 * HOUR + CONTEXT));
        assert!(!publication.due());
        publication.last -= PUBLISH_INTERVAL;
        assert!(publication.due());
    }
}
