use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

use super::trades::weekly_session_anchor_ms;

const MAX_PROFILE_BINS: usize = 4096;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct VolumeProfileBin {
    pub price: f64,
    pub quote_volume: f64,
    pub in_value_area: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct VolumeProfileSnapshot {
    pub session_start: u64,
    pub observed_from: Option<u64>,
    pub observed_to: Option<u64>,
    pub bin_size: f64,
    pub value_area_pct: f64,
    pub total_quote_volume: f64,
    pub point_of_control: Option<f64>,
    pub value_area_low: Option<f64>,
    pub value_area_high: Option<f64>,
    pub source: String,
    pub coverage: String,
    pub bins: Vec<VolumeProfileBin>,
}

/// Exact volume-at-price aggregation for locally observed BTCUSDT perpetual-futures trades.
pub struct VolumeProfile {
    bin_size: f64,
    value_area_pct: f64,
    session_start_utc: NaiveTime,
    session_start_ms: u64,
    observed_from_ms: Option<u64>,
    observed_to_ms: Option<u64>,
    bins: BTreeMap<i64, f64>,
    total_quote_volume: f64,
    backfill_in_progress: bool,
    session_backfill_complete: bool,
}

impl VolumeProfile {
    #[must_use]
    pub fn new(bin_size: f64, value_area_pct: f64, session_start_utc: NaiveTime) -> Self {
        Self {
            bin_size,
            value_area_pct,
            session_start_utc,
            session_start_ms: 0,
            observed_from_ms: None,
            observed_to_ms: None,
            bins: BTreeMap::new(),
            total_quote_volume: 0.0,
            backfill_in_progress: false,
            session_backfill_complete: false,
        }
    }

    #[must_use]
    pub fn session_start_for(&self, timestamp_ms: u64) -> u64 {
        weekly_session_anchor_ms(timestamp_ms, self.session_start_utc)
    }

    /// Records a futures print. Returns false for stale, invalid, or capacity-exceeding input.
    pub fn observe(&mut self, price: f64, quantity: f64, timestamp_ms: u64) -> bool {
        if !price.is_finite()
            || !quantity.is_finite()
            || price <= 0.0
            || quantity <= 0.0
            || timestamp_ms == 0
        {
            return false;
        }

        let session_start = self.session_start_for(timestamp_ms);
        if self.session_start_ms == 0 || session_start > self.session_start_ms {
            self.reset(session_start);
        } else if session_start < self.session_start_ms {
            return false;
        }

        let bin_index = (price / self.bin_size).floor() as i64;
        if !self.bins.contains_key(&bin_index) && self.bins.len() >= MAX_PROFILE_BINS {
            return false;
        }

        let quote_volume = price * quantity;
        *self.bins.entry(bin_index).or_default() += quote_volume;
        self.total_quote_volume += quote_volume;
        self.observed_from_ms = Some(
            self.observed_from_ms
                .map_or(timestamp_ms, |current| current.min(timestamp_ms)),
        );
        self.observed_to_ms = Some(
            self.observed_to_ms
                .map_or(timestamp_ms, |current| current.max(timestamp_ms)),
        );
        true
    }

    pub fn observe_scaled(
        &mut self,
        price_hundredths: u64,
        quantity_hundred_millionths: u64,
        timestamp_ms: u64,
    ) -> bool {
        self.observe(
            price_hundredths as f64 / 100.0,
            quantity_hundred_millionths as f64 / 100_000_000.0,
            timestamp_ms,
        )
    }

    pub fn mark_backfill_in_progress(&mut self) {
        self.backfill_in_progress = true;
    }

    pub fn mark_session_backfill_complete(&mut self) {
        self.backfill_in_progress = false;
        self.session_backfill_complete = true;
    }

    pub fn restore_snapshot(&mut self, snapshot: VolumeProfileSnapshot) -> bool {
        if snapshot.session_start == 0
            || (snapshot.bin_size - self.bin_size).abs() > f64::EPSILON
            || (snapshot.value_area_pct - self.value_area_pct).abs() > f64::EPSILON
            || snapshot.bins.iter().any(|bin| {
                !bin.price.is_finite()
                    || !bin.quote_volume.is_finite()
                    || bin.price <= 0.0
                    || bin.quote_volume <= 0.0
            })
        {
            return false;
        }

        self.session_start_ms = snapshot.session_start;
        self.observed_from_ms = snapshot.observed_from;
        self.observed_to_ms = snapshot.observed_to;
        self.bins.clear();
        self.total_quote_volume = 0.0;
        for bin in snapshot.bins {
            let index = (bin.price / self.bin_size).floor() as i64;
            *self.bins.entry(index).or_default() += bin.quote_volume;
            self.total_quote_volume += bin.quote_volume;
        }
        self.backfill_in_progress = snapshot.coverage == "exchange_backfill_in_progress";
        self.session_backfill_complete = snapshot.coverage == "exchange_backfilled_and_live";
        true
    }

    #[must_use]
    pub fn snapshot(&self) -> VolumeProfileSnapshot {
        let point_of_control_index = self
            .bins
            .iter()
            .max_by(|(left_index, left_volume), (right_index, right_volume)| {
                left_volume
                    .total_cmp(right_volume)
                    .then_with(|| right_index.cmp(left_index))
            })
            .map(|(index, _)| *index);
        let value_area = point_of_control_index.map(|poc| self.value_area_indices(poc));
        let selected = value_area
            .as_ref()
            .map_or_else(BTreeSet::new, |(indices, _, _)| indices.clone());

        VolumeProfileSnapshot {
            session_start: self.session_start_ms,
            observed_from: self.observed_from_ms,
            observed_to: self.observed_to_ms,
            bin_size: self.bin_size,
            value_area_pct: self.value_area_pct,
            total_quote_volume: self.total_quote_volume,
            point_of_control: point_of_control_index.map(|index| self.bin_center(index)),
            value_area_low: value_area
                .as_ref()
                .map(|(_, low, _)| self.bin_center(*low) - self.bin_size / 2.0),
            value_area_high: value_area
                .as_ref()
                .map(|(_, _, high)| self.bin_center(*high) + self.bin_size / 2.0),
            source: "binance_btcusdt_perpetual_trades".to_string(),
            coverage: if self.session_backfill_complete {
                "exchange_backfilled_and_live"
            } else if self.backfill_in_progress {
                "exchange_backfill_in_progress"
            } else {
                "locally_observed"
            }
            .to_string(),
            bins: self
                .bins
                .iter()
                .map(|(index, volume)| VolumeProfileBin {
                    price: self.bin_center(*index),
                    quote_volume: *volume,
                    in_value_area: selected.contains(index),
                })
                .collect(),
        }
    }

    fn reset(&mut self, session_start_ms: u64) {
        self.session_start_ms = session_start_ms;
        self.observed_from_ms = None;
        self.observed_to_ms = None;
        self.bins.clear();
        self.total_quote_volume = 0.0;
        self.backfill_in_progress = false;
        self.session_backfill_complete = false;
    }

    fn bin_center(&self, index: i64) -> f64 {
        (index as f64 + 0.5) * self.bin_size
    }

    fn value_area_indices(&self, poc: i64) -> (BTreeSet<i64>, i64, i64) {
        let target = self.total_quote_volume * self.value_area_pct / 100.0;
        let entries: Vec<(i64, f64)> = self.bins.iter().map(|(i, v)| (*i, *v)).collect();
        let mut position = entries
            .iter()
            .position(|(index, _)| *index == poc)
            .unwrap_or_default();
        let mut low = position;
        let mut high = position;
        let mut selected = BTreeSet::from([poc]);
        let mut accumulated = entries[position].1;

        while accumulated < target && (low > 0 || high + 1 < entries.len()) {
            let lower_volume = low.checked_sub(1).map(|index| entries[index].1);
            let upper_volume = entries.get(high + 1).map(|(_, volume)| *volume);

            if upper_volume.unwrap_or(f64::NEG_INFINITY) > lower_volume.unwrap_or(f64::NEG_INFINITY)
            {
                high += 1;
                position = high;
            } else {
                low -= 1;
                position = low;
            }
            accumulated += entries[position].1;
            selected.insert(entries[position].0);
        }

        (selected, entries[low].0, entries[high].0)
    }
}

#[cfg(test)]
mod tests {
    use super::VolumeProfile;
    use chrono::NaiveTime;

    fn profile() -> VolumeProfile {
        VolumeProfile::new(10.0, 70.0, NaiveTime::from_hms_opt(13, 30, 0).unwrap())
    }

    #[test]
    fn computes_poc_and_contiguous_value_area_from_quote_volume() {
        let mut profile = profile();
        let monday = 1_704_117_600_000;
        assert!(profile.observe(100.0, 1.0, monday));
        assert!(profile.observe(110.0, 3.0, monday + 1));
        assert!(profile.observe(120.0, 1.0, monday + 2));

        let snapshot = profile.snapshot();
        assert_eq!(snapshot.point_of_control, Some(115.0));
        assert_eq!(snapshot.value_area_low, Some(110.0));
        assert_eq!(snapshot.value_area_high, Some(130.0));
        assert_eq!(
            snapshot.bins.iter().filter(|bin| bin.in_value_area).count(),
            2
        );
        assert_eq!(snapshot.source, "binance_btcusdt_perpetual_trades");
    }

    #[test]
    fn resets_at_weekly_session_and_rejects_stale_replay() {
        let mut profile = profile();
        let first_week = 1_704_117_600_000;
        let next_week = first_week + 7 * 24 * 60 * 60 * 1000;
        assert!(profile.observe(100.0, 1.0, first_week));
        assert!(profile.observe(200.0, 1.0, next_week));
        assert!(!profile.observe(100.0, 1.0, first_week + 1));

        let snapshot = profile.snapshot();
        assert_eq!(snapshot.bins.len(), 1);
        assert_eq!(snapshot.point_of_control, Some(205.0));
    }

    #[test]
    fn scaled_storage_values_round_trip_into_profile_units() {
        let mut profile = profile();
        assert!(profile.observe_scaled(10_025, 50_000_000, 1_704_117_600_000));
        let snapshot = profile.snapshot();
        assert!((snapshot.total_quote_volume - 50.125).abs() < 1e-9);
    }

    #[test]
    fn reports_session_backfill_lifecycle_without_changing_source() {
        let mut profile = profile();
        assert!(profile.observe(100.0, 1.0, 1_704_117_600_000));
        assert_eq!(profile.snapshot().coverage, "locally_observed");
        profile.mark_backfill_in_progress();
        assert_eq!(profile.snapshot().coverage, "exchange_backfill_in_progress");
        profile.mark_session_backfill_complete();
        let snapshot = profile.snapshot();
        assert_eq!(snapshot.coverage, "exchange_backfilled_and_live");
        assert_eq!(snapshot.source, "binance_btcusdt_perpetual_trades");
    }
}
