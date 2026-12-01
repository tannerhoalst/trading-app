use crate::domain::{FundingMetrics, MetricSource, OpenInterestOhlc, TotalData};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// Fourteen displayed days plus 1,440 prior 5m candles and one bucket of alignment padding.
// Keep in sync with frontend/src/lib/market/retention.js.
pub(crate) const PRICE_HISTORY_MINUTES: usize = 14 * 24 * 60 + 1_440 * 5 + 5;

/// Bounded one-minute state used for history snapshots and live chart updates.
#[derive(Debug, Clone, Serialize)]
pub struct MinuteHistory {
    data: VecDeque<TotalData>,
    #[serde(skip)]
    pending_funding: BTreeMap<u64, FundingMetrics>,
    #[serde(skip)]
    dirty_funding: BTreeSet<u64>,
    #[serde(skip)]
    dirty_rows: BTreeSet<u64>,
    capacity: usize,
}

fn certified_trade_flow(row: &TotalData) -> bool {
    matches!(
        row.provenance.perp_cvd,
        MetricSource::LiveStream | MetricSource::PersistedLive
    ) && row.trade_delta.is_some_and(|d| {
        d.complete
            && d.finalized
            && d.universe_mask == crate::domain::Venue::TRADE_MASK
            && d.coverage_mask == crate::domain::Venue::TRADE_MASK
    })
}

impl Default for MinuteHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl MinuteHistory {
    #[must_use]
    pub fn new() -> Self {
        Self {
            data: VecDeque::with_capacity(PRICE_HISTORY_MINUTES),
            pending_funding: BTreeMap::new(),
            dirty_funding: BTreeSet::new(),
            dirty_rows: BTreeSet::new(),
            capacity: PRICE_HISTORY_MINUTES,
        }
    }

    #[cfg(test)]
    fn with_capacity_for_test(capacity: usize) -> Self {
        Self {
            data: VecDeque::with_capacity(capacity),
            pending_funding: BTreeMap::new(),
            dirty_funding: BTreeSet::new(),
            dirty_rows: BTreeSet::new(),
            capacity,
        }
    }

    /// Insert or replace a minute. Returns true when a new minute was appended.
    pub fn push(&mut self, mut item: TotalData) -> bool {
        if item.funding.funding_rate.is_some()
            && item.provenance.funding == MetricSource::Unavailable
        {
            item.provenance.funding = MetricSource::LiveStream;
        }
        if let Some(metrics) = self.pending_funding.remove(&item.candle_open_time_secs) {
            item.funding = metrics;
            item.provenance.funding = MetricSource::LiveStream;
        }
        let position = self
            .data
            .partition_point(|row| row.candle_open_time_secs < item.candle_open_time_secs);
        if let Some(existing) = self
            .data
            .get_mut(position)
            .filter(|row| row.candle_open_time_secs == item.candle_open_time_secs)
        {
            // Price-builder updates must not erase independently collected funding.
            if item.funding == FundingMetrics::default() {
                item.funding = existing.funding;
                item.provenance.funding = existing.provenance.funding;
            }
            // A delayed live update cannot undo reconciled closed-minute inputs.
            if existing.provenance.candle == MetricSource::FuturesKline {
                item.candle = existing.candle.clone();
                item.candle_checked_at_ms = existing.candle_checked_at_ms;
                item.provenance.candle = existing.provenance.candle;
            }
            if !certified_trade_flow(&item)
                && (existing.provenance.perp_cvd == MetricSource::HistoricalArchive
                    || certified_trade_flow(existing))
            {
                item.trade_delta = existing.trade_delta;
                item.provenance.perp_cvd = existing.provenance.perp_cvd;
                item.provenance.spot_cvd = existing.provenance.spot_cvd;
            }
            if !item.provenance.open_interest.is_available() {
                item.open_interest = existing.open_interest;
                item.open_interest_ohlc = existing.open_interest_ohlc;
                item.provenance.open_interest = existing.provenance.open_interest;
            }
            item.perp_bands = crate::domain::PerpBandMinute::merge(
                existing.perp_bands.as_deref(),
                item.perp_bands.as_deref(),
                false,
            );
            if revise(existing, &mut item) {
                self.dirty_rows.insert(item.candle_open_time_secs);
            }
            *existing = item;
            return false;
        }
        let mut insert_at = position;
        if self.data.len() == self.capacity {
            if insert_at == 0 {
                return false;
            }
            insert_at -= 1;
            if let Some(evicted) = self.data.pop_front() {
                self.dirty_funding.remove(&evicted.candle_open_time_secs);
                self.dirty_rows.remove(&evicted.candle_open_time_secs);
            }
        }
        item.revisions.candle = item.revisions.candle.max(1);
        item.revisions.trades = item.revisions.trades.max(1);
        self.dirty_rows.insert(item.candle_open_time_secs);
        self.data.insert(insert_at, item);
        true
    }

    pub fn replace_all(&mut self, rows: Vec<TotalData>) {
        let mut merged = rows
            .into_iter()
            .map(|row| (row.candle_open_time_secs, row))
            .collect::<BTreeMap<_, _>>();
        // History may finish loading after independent live updates. Merge while holding the
        // buffer lock so an in-flight snapshot cannot erase a candle or derivative correction.
        for row in &self.data {
            if row.provenance.candle == MetricSource::LiveStream {
                merged.insert(row.candle_open_time_secs, row.clone());
            } else if self.dirty_funding.contains(&row.candle_open_time_secs) {
                if let Some(target) = merged.get_mut(&row.candle_open_time_secs) {
                    target.funding = row.funding;
                    target.provenance.funding = row.provenance.funding;
                }
            }
        }
        for (time, row) in &mut merged {
            if let Some(metrics) = self.pending_funding.remove(time) {
                row.funding = metrics;
                row.provenance.funding = MetricSource::LiveStream;
                self.dirty_funding.insert(*time);
            }
        }
        while merged.len() > self.capacity {
            merged.pop_first();
        }
        self.dirty_funding.retain(|time| merged.contains_key(time));
        self.dirty_rows.retain(|time| merged.contains_key(time));
        self.data = merged.into_values().collect();
    }

    /// Price bootstrap has no authority over the independently reconstructed indicators.
    pub fn merge_prices(&mut self, mut rows: Vec<TotalData>) {
        for row in &mut rows {
            if let Ok(index) = self
                .data
                .binary_search_by_key(&row.candle_open_time_secs, |r| r.candle_open_time_secs)
            {
                let previous = &self.data[index];
                row.perp_bands = previous.perp_bands.clone();
                row.trade_delta = previous.trade_delta;
                row.provenance.perp_cvd = previous.provenance.perp_cvd;
                row.provenance.spot_cvd = previous.provenance.spot_cvd;
                row.open_interest = previous.open_interest;
                row.open_interest_ohlc = previous.open_interest_ohlc;
                row.provenance.open_interest = previous.provenance.open_interest;
                row.funding = previous.funding;
                row.provenance.funding = previous.provenance.funding;
            }
        }
        self.merge_archive(rows);
    }

    /// Reconcile fields under the buffer lock. Archive refreshes replace provisional
    /// values; finalized complete live trade flow and live OI/funding retain authority.
    pub fn merge_archive(&mut self, rows: Vec<TotalData>) {
        let mut missing = Vec::new();
        for source in rows {
            let Ok(index) = self
                .data
                .binary_search_by_key(&source.candle_open_time_secs, |r| r.candle_open_time_secs)
            else {
                missing.push(source);
                continue;
            };
            let target = &mut self.data[index];
            let before = target.clone();
            if source.provenance.candle == MetricSource::FuturesKline
                && source.candle_checked_at_ms >= target.candle_checked_at_ms
            {
                target.candle = source.candle.clone();
                target.candle_checked_at_ms = source.candle_checked_at_ms;
                target.provenance.candle = MetricSource::FuturesKline;
            }
            target.perp_bands = crate::domain::PerpBandMinute::merge(
                target.perp_bands.as_deref(),
                source.perp_bands.as_deref(),
                true,
            );
            let replace = |origin| {
                matches!(
                    origin,
                    MetricSource::Unavailable | MetricSource::HistoricalArchive
                )
            };
            // Legacy persisted rows can have live weekly-CVD provenance without
            // the candle deltas required by rolling CVD. Protect observations,
            // not that legacy marker. Never erase a valid delta with a gap.
            if source.trade_delta.is_some() && !certified_trade_flow(target) {
                target.trade_delta = source.trade_delta;
                target.provenance.perp_cvd = source.provenance.perp_cvd;
                target.provenance.spot_cvd = source.provenance.spot_cvd;
            }
            // Enrich legacy live deltas that predate tape counts without replacing their CVD.
            if let (Some(target_delta), Some(source_delta)) =
                (&mut target.trade_delta, source.trade_delta)
            {
                if target_delta.trade_count.is_none() {
                    target_delta.trade_count = source_delta.trade_count;
                }
                // Recover the normalized-flow inputs as one coherent observation.
                // Mixing an archived denominator with a live (possibly partial)
                // numerator would manufacture a buy/sell pressure ratio.
                if (target_delta.perp_volume.is_none() || target_delta.spot_volume.is_none())
                    && source_delta.perp_volume.is_some()
                    && source_delta.spot_volume.is_some()
                {
                    *target_delta = source_delta;
                    target.provenance.perp_cvd = source.provenance.perp_cvd;
                    target.provenance.spot_cvd = source.provenance.spot_cvd;
                }
            }
            if replace(target.provenance.open_interest) {
                target.open_interest = source.open_interest;
                target.open_interest_ohlc = source.open_interest_ohlc;
                target.provenance.open_interest = source.provenance.open_interest;
            }
            // Derivatives have no per-field provenance in the wire protocol. Never replace
            // them on a locally recorded minute, including legitimate recorded zeros.
            if source.funding.funding_rate.is_some()
                && !matches!(
                    before.provenance.funding,
                    MetricSource::LiveStream | MetricSource::PersistedLive
                )
                && !self.dirty_funding.contains(&target.candle_open_time_secs)
            {
                target.funding = source.funding;
                target.provenance.funding = source.provenance.funding;
            }
            if revise(&before, target) {
                self.dirty_rows.insert(target.candle_open_time_secs);
            }
        }
        if !missing.is_empty() {
            for row in &mut missing {
                row.revisions.candle = row.revisions.candle.max(1);
                row.revisions.trades = row.revisions.trades.max(1);
                self.dirty_rows.insert(row.candle_open_time_secs);
            }
            missing.extend(self.data.iter().cloned());
            self.replace_all(missing);
        }
    }

    pub fn range(&self, range: std::ops::Range<u64>) -> Vec<TotalData> {
        let first = self
            .data
            .partition_point(|row| row.candle_open_time_secs < range.start);
        let end = self
            .data
            .partition_point(|row| row.candle_open_time_secs < range.end);
        self.data.range(first..end.max(first)).cloned().collect()
    }

    #[must_use]
    pub fn get_all_data(&self) -> Vec<TotalData> {
        self.data.iter().cloned().collect()
    }

    #[must_use]
    pub fn get_deduplicated_candles(&self) -> Vec<TotalData> {
        self.get_all_data()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Return completed live rows newer than the persistence cursor.
    /// Candle timestamps may be stored in seconds internally or milliseconds on the wire.
    #[must_use]
    pub fn completed_live_rows_after(
        &self,
        last_candle_open_time: Option<u64>,
        now_ms: u64,
        candle_interval_secs: u64,
    ) -> Vec<TotalData> {
        let interval_ms = candle_interval_secs.saturating_mul(1_000);
        self.data
            .iter()
            .filter(|row| {
                row.provenance.candle == MetricSource::LiveStream
                    || self.dirty_funding.contains(&row.candle_open_time_secs)
                    || self.dirty_rows.contains(&row.candle_open_time_secs)
            })
            .filter(|row| {
                last_candle_open_time.is_none_or(|last| row.candle_open_time_secs > last)
                    || self.dirty_funding.contains(&row.candle_open_time_secs)
                    || self.dirty_rows.contains(&row.candle_open_time_secs)
            })
            .filter(|row| {
                let open_ms = crate::domain::time::UnixSeconds(row.candle_open_time_secs)
                    .to_millis()
                    .0;
                open_ms.saturating_add(interval_ms) <= now_ms
            })
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn latest_completed_live_row(
        &self,
        now_ms: u64,
        candle_interval_secs: u64,
    ) -> Option<TotalData> {
        self.completed_live_rows_after(None, now_ms, candle_interval_secs)
            .pop()
    }

    pub fn update_funding(&mut self, time: u64, metrics: FundingMetrics) {
        if let Some(row) = self
            .data
            .iter_mut()
            .rev()
            .find(|row| row.candle_open_time_secs == time)
        {
            if row.funding != metrics {
                row.funding = metrics;
                row.provenance.funding = MetricSource::LiveStream;
                self.dirty_funding.insert(time);
            }
        } else {
            self.pending_funding.insert(time, metrics);
            while self.pending_funding.len() > 5 {
                self.pending_funding.pop_first();
            }
        }
    }

    /// Acknowledge only the version written, retaining concurrent late-event corrections.
    pub fn mark_funding_persisted(&mut self, time: u64, metrics: FundingMetrics) {
        if self
            .data
            .iter()
            .any(|row| row.candle_open_time_secs == time && row.funding == metrics)
        {
            self.dirty_funding.remove(&time);
        }
    }

    pub fn update_open_interest_for_candle(
        &mut self,
        candle_open_time_secs: u64,
        ohlc: OpenInterestOhlc,
    ) -> bool {
        let Some(row) = self
            .data
            .iter_mut()
            .rev()
            .find(|row| row.candle_open_time_secs == candle_open_time_secs)
        else {
            return false;
        };
        row.open_interest = ohlc.close;
        row.open_interest_ohlc = Some(ohlc);
        row.provenance.open_interest = MetricSource::LiveStream;
        true
    }

    pub fn mark_row_persisted(&mut self, saved: &TotalData) {
        let time = saved.candle_open_time_secs;
        if self
            .data
            .iter()
            .any(|row| row.candle_open_time_secs == time && row.revisions == saved.revisions)
        {
            self.dirty_rows.remove(&time);
        }
        self.mark_funding_persisted(time, saved.funding);
    }

    /// A newly discovered gap can invalidate an already published live minute.
    /// Its archive replacement remains authoritative and does not inherit the live gap.
    pub fn invalidate_trade_coverage(&mut self, time: u64, trade_mask: u16) -> bool {
        let Some(row) = self
            .data
            .iter_mut()
            .find(|r| r.candle_open_time_secs == time)
        else {
            return false;
        };
        let mut changed = false;
        if let Some(bands) = row.perp_bands.as_mut() {
            for venue in crate::domain::Venue::PERP_VENUES {
                let bit = 1 << venue as usize;
                if trade_mask & (1 << (2 * venue as usize)) != 0 && bands.archived & bit == 0 {
                    changed |= bands.certified & bit != 0;
                    bands.certified &= !bit;
                }
            }
        }
        if row.provenance.perp_cvd != MetricSource::HistoricalArchive {
            if let Some(delta) = &mut row.trade_delta {
                changed |= delta.complete || delta.coverage_mask & trade_mask != 0;
                delta.complete = false;
                delta.coverage_mask &= !trade_mask;
            }
        }
        if !changed {
            return false;
        }
        row.revisions.trades = row.revisions.trades.saturating_add(1);
        self.dirty_rows.insert(time);
        true
    }
}

/// Allocate per-field revisions only when canonical values or their authority change.
fn revise(before: &TotalData, after: &mut TotalData) -> bool {
    let candle =
        before.candle != after.candle || before.provenance.candle != after.provenance.candle;
    let trades = before.perp_bands != after.perp_bands
        || before.trade_delta != after.trade_delta
        || before.provenance.perp_cvd != after.provenance.perp_cvd
        || before.provenance.spot_cvd != after.provenance.spot_cvd;
    after.revisions.candle = before
        .revisions
        .candle
        .max(after.revisions.candle)
        .saturating_add(u64::from(candle))
        .max(1);
    after.revisions.trades = before
        .revisions
        .trades
        .max(after.revisions.trades)
        .saturating_add(u64::from(trades))
        .max(1);
    candle || trades || before.open_interest_ohlc != after.open_interest_ohlc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Candle, DataProvenance};

    fn row(time: u64) -> TotalData {
        TotalData {
            oi_five_minute: None,
            perp_bands: None,
            candle_checked_at_ms: 0,
            revisions: Default::default(),
            candle_open_time_secs: time,
            current_time_ms: time * 1_000,
            candle: Candle {
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1_000.0,
            },
            open_interest: 0.0,
            open_interest_ohlc: None,
            trade_delta: None,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            funding: Default::default(),
            provenance: DataProvenance::default(),
        }
    }

    #[test]
    fn default_buffer_keeps_display_history_and_hidden_price_warmup() {
        let mut buffer = MinuteHistory::new();
        buffer.replace_all(
            (0..=PRICE_HISTORY_MINUTES as u64)
                .map(|i| row(i * 60))
                .collect(),
        );
        let rows = buffer.get_deduplicated_candles();
        assert_eq!(rows.len(), PRICE_HISTORY_MINUTES);
        assert_eq!(rows[0].candle_open_time_secs, 60);
        let displayed_start = rows.last().unwrap().candle_open_time_secs - (14 * 24 * 60 - 1) * 60;
        assert!(displayed_start - rows[0].candle_open_time_secs >= 1_440 * 5 * 60);
    }

    #[test]
    fn replaces_same_minute_and_evicts_oldest() {
        let mut buffer = MinuteHistory::with_capacity_for_test(2);
        assert!(buffer.push(row(1)));
        assert!(buffer.push(row(2)));
        let mut replacement = row(2);
        replacement.candle.close = 105.0;
        assert!(!buffer.push(replacement));
        assert!(buffer.push(row(3)));
        assert!(!buffer.push(row(1)));
        let rows = buffer.get_all_data();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].candle_open_time_secs, 2);
        assert_eq!(rows[0].candle.close, 105.0);
    }

    #[test]
    fn persistence_selects_every_completed_live_minute_without_the_forming_candle() {
        let mut buffer = MinuteHistory::new();
        let mut first = row(1_700_000_000);
        first.provenance.candle = MetricSource::LiveStream;
        let mut second = row(1_700_000_060);
        second.provenance.candle = MetricSource::LiveStream;
        let mut forming = row(1_700_000_120);
        forming.provenance.candle = MetricSource::LiveStream;
        buffer.push(first);
        buffer.push(second);
        buffer.push(forming);

        let now_ms = 1_700_000_150_000;
        let completed = buffer.completed_live_rows_after(None, now_ms, 60);
        assert_eq!(completed.len(), 2);
        assert_eq!(completed[1].candle_open_time_secs, 1_700_000_060);
        buffer.mark_row_persisted(&completed[0]);
        let after_cursor = buffer.completed_live_rows_after(Some(1_700_000_000), now_ms, 60);
        assert_eq!(after_cursor.len(), 1);
        assert_eq!(after_cursor[0].candle_open_time_secs, 1_700_000_060);
    }
    #[test]
    fn derivatives_survive_price_replacement_and_late_corrections_are_persisted() {
        let mut buffer = MinuteHistory::new();
        let time = 1_700_000_000;
        let metrics = FundingMetrics {
            funding_rate: Some(-0.0001),
            funding_venues: 3,
        };
        buffer.update_funding(time, metrics);
        let mut candle = row(time);
        candle.provenance.candle = MetricSource::LiveStream;
        buffer.push(candle.clone());
        buffer.push(candle);
        assert_eq!(buffer.get_all_data()[0].funding, metrics);
        buffer.mark_row_persisted(&buffer.get_all_data()[0]);
        let updated = FundingMetrics {
            funding_rate: Some(0.0002),
            ..metrics
        };
        buffer.update_funding(time, updated);
        // A writer finishing an older version cannot clear a late update.
        buffer.mark_funding_persisted(time, metrics);
        assert_eq!(
            buffer
                .completed_live_rows_after(Some(time + 60), (time + 120) * 1_000, 60)
                .len(),
            1
        );
        buffer.mark_funding_persisted(time, updated);
        assert!(buffer
            .completed_live_rows_after(Some(time + 60), (time + 120) * 1_000, 60)
            .is_empty());
    }
    #[test]
    fn late_history_keeps_live_and_pending_derivative_observations() {
        let mut buffer = MinuteHistory::new();
        let first = 1_700_000_000;
        let metrics = FundingMetrics {
            funding_rate: Some(0.0001),
            funding_venues: 1,
        };
        buffer.update_funding(first, metrics);
        buffer.replace_all(vec![row(first)]);
        assert_eq!(buffer.get_all_data()[0].funding, metrics);
        let updated = FundingMetrics {
            funding_rate: Some(0.0002),
            ..metrics
        };
        buffer.update_funding(first, updated);
        buffer.replace_all(vec![row(first)]);
        assert_eq!(buffer.get_all_data()[0].funding, updated);
        assert_eq!(
            buffer
                .completed_live_rows_after(Some(first + 60), (first + 120) * 1_000, 60)
                .len(),
            1
        );
    }
    #[test]
    fn archive_corrections_replace_partial_live_and_late_live_cannot_revert_them() {
        let mut buffer = MinuteHistory::new();
        let mut live = row(120);
        live.provenance.candle = MetricSource::LiveStream;
        live.provenance.perp_cvd = MetricSource::LiveStream;
        live.provenance.spot_cvd = MetricSource::LiveStream;
        live.trade_delta = Some(crate::domain::TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            perp: 100.0,
            ..Default::default()
        });
        buffer.push(live.clone());
        let original = buffer.get_all_data()[0].clone();
        let mut archive = live.clone();
        archive.candle.close = 101.0;
        archive.provenance.candle = MetricSource::FuturesKline;
        archive.provenance.perp_cvd = MetricSource::HistoricalArchive;
        archive.provenance.spot_cvd = MetricSource::HistoricalArchive;
        archive.trade_delta.as_mut().unwrap().perp = 1_000.0;
        buffer.merge_archive(vec![archive.clone()]);
        let corrected = buffer.get_all_data()[0].clone();
        assert_eq!(corrected.trade_delta.unwrap().perp, 1_000.0);
        assert_eq!(corrected.candle.close, 101.0);
        assert!(corrected.revisions.trades > original.revisions.trades);
        assert!(corrected.revisions.candle > original.revisions.candle);
        buffer.mark_row_persisted(&original);
        assert_eq!(
            buffer
                .completed_live_rows_after(Some(180), 240_000, 60)
                .len(),
            1
        );
        buffer.merge_archive(vec![archive]);
        buffer.push(live);
        assert_eq!(buffer.get_all_data()[0].revisions, corrected.revisions);
        assert_eq!(buffer.get_all_data()[0].trade_delta, corrected.trade_delta);
        assert_eq!(buffer.get_all_data()[0].candle, corrected.candle);
        buffer.mark_row_persisted(&corrected);
        assert!(buffer
            .completed_live_rows_after(Some(180), 240_000, 60)
            .is_empty());
    }

    #[test]
    fn finalized_live_flow_supersedes_an_archive_estimate_in_either_arrival_order() {
        let mut archive = row(120);
        archive.provenance.perp_cvd = MetricSource::HistoricalArchive;
        archive.trade_delta = Some(crate::domain::TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            coverage_mask: crate::domain::Venue::TRADE_MASK,
            perp_volume: Some(20.0),
            spot_volume: Some(10.0),
            finalized: true,
            ..Default::default()
        });
        let mut live = archive.clone();
        live.provenance.perp_cvd = MetricSource::PersistedLive;
        let delta = live.trade_delta.as_mut().unwrap();
        delta.complete = true;
        delta.perp = 7.0;
        delta.perp_volume = Some(15.0);
        for archive_first in [true, false] {
            let mut buffer = MinuteHistory::new();
            if archive_first {
                buffer.merge_archive(vec![archive.clone()]);
            }
            buffer.push(live.clone());
            buffer.merge_archive(vec![archive.clone()]);
            assert_eq!(buffer.get_all_data()[0].trade_delta, live.trade_delta);
        }
    }
    #[test]
    fn discovered_gap_revokes_complete_live_and_allows_recovery_with_a_new_revision() {
        let mut buffer = MinuteHistory::new();
        let mut live = row(120);
        live.provenance.perp_cvd = MetricSource::PersistedLive;
        live.provenance.spot_cvd = MetricSource::PersistedLive;
        live.trade_delta = Some(crate::domain::TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            perp: 100.0,
            complete: true,
            coverage_mask: crate::domain::Venue::TRADE_MASK,
            finalized: true,
            ..Default::default()
        });
        buffer.push(live.clone());
        let revision = buffer.get_all_data()[0].revisions.trades;
        let mut archive = live.clone();
        archive.trade_delta.as_mut().unwrap().perp = 1_000.0;
        archive.provenance.perp_cvd = MetricSource::HistoricalArchive;
        archive.provenance.spot_cvd = MetricSource::HistoricalArchive;
        buffer.merge_archive(vec![archive.clone()]);
        assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 100.0);
        assert!(buffer.invalidate_trade_coverage(120, 1 << 3));
        assert!(!buffer.get_all_data()[0].trade_delta.unwrap().complete);
        assert_eq!(
            buffer.get_all_data()[0].trade_delta.unwrap().coverage_mask,
            crate::domain::Venue::TRADE_MASK & !(1 << 3)
        );
        assert!(buffer.get_all_data()[0].revisions.trades > revision);
        buffer.merge_archive(vec![archive]);
        assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 1_000.0);
        assert!(!buffer.invalidate_trade_coverage(120, 1 << 3));
    }
    #[test]
    fn price_only_refresh_preserves_indicators_and_rejects_older_cached_prices() {
        let mut buffer = MinuteHistory::new();
        let mut enriched = row(120);
        enriched.candle_checked_at_ms = 200;
        enriched.provenance.candle = MetricSource::FuturesKline;
        enriched.provenance.open_interest = MetricSource::HistoricalArchive;
        enriched.open_interest = 50.0;
        enriched.open_interest_ohlc = Some(OpenInterestOhlc::new(50.0));
        enriched.trade_delta = Some(crate::domain::TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            perp: 1_000.0,
            ..Default::default()
        });
        enriched.provenance.perp_cvd = MetricSource::HistoricalArchive;
        enriched.provenance.spot_cvd = MetricSource::HistoricalArchive;
        buffer.replace_all(vec![enriched.clone()]);
        let mut price = row(120);
        price.provenance.candle = MetricSource::FuturesKline;
        price.candle_checked_at_ms = 100;
        price.candle.close = 99.0;
        buffer.merge_prices(vec![price.clone()]);
        assert_eq!(buffer.get_all_data()[0].candle.close, 100.0);
        price.candle_checked_at_ms = 300;
        buffer.merge_prices(vec![price]);
        let updated = &buffer.get_all_data()[0];
        assert_eq!(updated.candle.close, 99.0);
        assert_eq!(updated.open_interest, 50.0);
        assert_eq!(updated.trade_delta, enriched.trade_delta);
    }
}
