use crate::math::types::{MetricSource, TotalData, UsdPremium};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

const WEEKLY_MINUTES: usize = 7 * 24 * 60;

/// Bounded one-minute state used for history snapshots and live chart updates.
#[derive(Debug, Clone, Serialize)]
pub struct RollingWeeklyData {
    data: VecDeque<TotalData>,
    #[serde(skip)]
    pending_premium: BTreeMap<u64, UsdPremium>,
    capacity: usize,
}

impl Default for RollingWeeklyData {
    fn default() -> Self {
        Self::new()
    }
}

impl RollingWeeklyData {
    #[must_use]
    pub fn new() -> Self {
        Self {
            data: VecDeque::with_capacity(WEEKLY_MINUTES),
            pending_premium: BTreeMap::new(),
            capacity: WEEKLY_MINUTES,
        }
    }

    #[cfg(test)]
    fn with_capacity_for_test(capacity: usize) -> Self {
        Self {
            data: VecDeque::with_capacity(capacity),
            pending_premium: BTreeMap::new(),
            capacity,
        }
    }

    /// Insert or replace a minute. Returns true when a new minute was appended.
    pub fn push(&mut self, mut item: TotalData) -> bool {
        if let Some(premium) = self.pending_premium.remove(&item.candle_open_time) {
            item.premium = premium;
            item.provenance.premium = MetricSource::LiveStream;
        }
        if let Some(existing) = self
            .data
            .iter_mut()
            .find(|row| row.candle_open_time == item.candle_open_time)
        {
            *existing = item;
            return false;
        }
        if self.data.len() == self.capacity {
            let _ = self.data.pop_front();
        }
        self.data.push_back(item);
        true
    }

    pub fn replace_all(&mut self, mut rows: Vec<TotalData>) {
        rows.sort_unstable_by_key(|row| row.candle_open_time);
        rows.dedup_by_key(|row| row.candle_open_time);
        if rows.len() > self.capacity {
            rows.drain(..rows.len() - self.capacity);
        }
        self.data = rows.into();
        self.pending_premium.clear();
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
            .filter(|row| row.provenance.candle == MetricSource::LiveStream)
            .filter(|row| last_candle_open_time.is_none_or(|last| row.candle_open_time > last))
            .filter(|row| {
                let open_ms = if row.candle_open_time < 1_000_000_000_000 {
                    row.candle_open_time.saturating_mul(1_000)
                } else {
                    row.candle_open_time
                };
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

    pub fn update_open_interest_for_candle(
        &mut self,
        candle_open_time: u64,
        open_interest: f64,
    ) -> bool {
        let Some(row) = self
            .data
            .iter_mut()
            .rev()
            .find(|row| row.candle_open_time == candle_open_time)
        else {
            return false;
        };
        row.open_interest = open_interest;
        row.provenance.open_interest = MetricSource::LiveStream;
        true
    }

    pub fn update_usd_premium_for_candle(
        &mut self,
        candle_open_time: u64,
        basis_bps: f64,
        perp_price: f64,
        spot_price: f64,
    ) -> Option<UsdPremium> {
        if !basis_bps.is_finite()
            || !perp_price.is_finite()
            || !spot_price.is_finite()
            || perp_price <= 0.0
            || spot_price <= 0.0
        {
            return None;
        }
        let premium = UsdPremium {
            basis_bps,
            perp_price,
            spot_price,
        };
        if let Some(row) = self
            .data
            .iter_mut()
            .rev()
            .find(|row| row.candle_open_time == candle_open_time)
        {
            row.premium = premium;
            row.provenance.premium = MetricSource::LiveStream;
        } else {
            self.pending_premium.insert(candle_open_time, premium);
        }
        Some(premium)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::types::{Candle, DataProvenance, DeviationBand};

    fn row(time: u64) -> TotalData {
        TotalData {
            candle_open_time: time,
            current_time: time * 1_000,
            candle: Candle {
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1_000.0,
            },
            bands: DeviationBand::default(),
            open_interest: 0.0,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            premium: UsdPremium::default(),
            provenance: DataProvenance::default(),
        }
    }

    #[test]
    fn replaces_same_minute_and_evicts_oldest() {
        let mut buffer = RollingWeeklyData::with_capacity_for_test(2);
        assert!(buffer.push(row(1)));
        assert!(buffer.push(row(2)));
        let mut replacement = row(2);
        replacement.candle.close = 105.0;
        assert!(!buffer.push(replacement));
        assert!(buffer.push(row(3)));
        let rows = buffer.get_all_data();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].candle_open_time, 2);
        assert_eq!(rows[0].candle.close, 105.0);
    }

    #[test]
    fn pending_premium_attaches_when_candle_arrives() {
        let mut buffer = RollingWeeklyData::new();
        let premium = buffer
            .update_usd_premium_for_candle(1, -5.0, 99.95, 100.0)
            .unwrap();
        assert_eq!(premium.basis_bps, -5.0);
        assert!(buffer.push(row(1)));
        assert_eq!(buffer.get_all_data()[0].premium.basis_bps, -5.0);
    }

    #[test]
    fn persistence_selects_every_completed_live_minute_without_the_forming_candle() {
        let mut buffer = RollingWeeklyData::new();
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
        assert_eq!(completed[1].candle_open_time, 1_700_000_060);
        let after_cursor = buffer.completed_live_rows_after(Some(1_700_000_000), now_ms, 60);
        assert_eq!(after_cursor.len(), 1);
        assert_eq!(after_cursor[0].candle_open_time, 1_700_000_060);
    }
}
