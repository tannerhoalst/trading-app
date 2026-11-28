use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

use crate::indicators::candles::weekly_session_anchor_ms;

const MAX_PROFILE_BINS: usize = 4096;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct OpenInterestProfileBin {
    pub price: f64,
    pub open_interest_added: f64,
    pub open_interest_removed: f64,
    pub net_open_interest: f64,
    pub open_interest_activity: f64,
    pub in_value_area: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct OpenInterestProfileSnapshot {
    pub session_start: u64,
    pub observed_from: Option<u64>,
    pub observed_to: Option<u64>,
    pub bin_size: f64,
    pub value_area_pct: f64,
    pub total_open_interest_activity: f64,
    pub net_open_interest_change: f64,
    pub point_of_control: Option<f64>,
    pub value_area_low: Option<f64>,
    pub value_area_high: Option<f64>,
    pub source: String,
    pub coverage: String,
    pub bins: Vec<OpenInterestProfileBin>,
}

#[derive(Clone, Copy, Debug, Default)]
struct BinActivity {
    added: f64,
    removed: f64,
}

impl BinActivity {
    fn activity(self) -> f64 {
        self.net().abs()
    }

    fn net(self) -> f64 {
        self.added - self.removed
    }
}

/// Open-interest change by contemporaneous BTCUSDT perpetual price.
///
/// Each observation is compared with the preceding observation. Increases and decreases in
/// contract open interest are accumulated separately in the price bin where the change was
/// observed, then netted for profile weighting. This avoids treating repeatedly polled, unchanged
/// OI or offsetting changes at one price as persistent activity.
#[derive(Clone, Debug)]
pub struct OpenInterestProfile {
    historical_bins: BTreeMap<i64, BinActivity>,
    historical_from_ms: Option<u64>,
    bin_size: f64,
    value_area_pct: f64,
    session_start_utc: NaiveTime,
    session_start_ms: u64,
    observed_from_ms: Option<u64>,
    observed_to_ms: Option<u64>,
    last_open_interest: Option<f64>,
    bins: BTreeMap<i64, BinActivity>,
    total_activity: f64,
    net_change: f64,
    historical_backfill_complete: bool,
}

impl OpenInterestProfile {
    #[must_use]
    pub fn new(bin_size: f64, value_area_pct: f64, session_start_utc: NaiveTime) -> Self {
        Self {
            historical_bins: BTreeMap::new(),
            historical_from_ms: None,
            bin_size,
            value_area_pct,
            session_start_utc,
            session_start_ms: 0,
            observed_from_ms: None,
            observed_to_ms: None,
            last_open_interest: None,
            bins: BTreeMap::new(),
            total_activity: 0.0,
            net_change: 0.0,
            historical_backfill_complete: false,
        }
    }

    #[must_use]
    pub fn session_start_for(&self, timestamp_ms: u64) -> u64 {
        weekly_session_anchor_ms(timestamp_ms, self.session_start_utc)
    }

    /// Records an OI level at the contemporaneous futures price.
    ///
    /// Returns false for invalid or out-of-order observations. The first valid observation seeds
    /// the delta calculation and therefore does not create profile activity on its own.
    pub fn observe(&mut self, price: f64, open_interest: f64, timestamp_ms: u64) -> bool {
        if !price.is_finite()
            || !open_interest.is_finite()
            || price <= 0.0
            || open_interest <= 0.0
            || timestamp_ms == 0
            || self
                .observed_to_ms
                .is_some_and(|observed_to| timestamp_ms <= observed_to)
        {
            return false;
        }

        let session_start = self.session_start_for(timestamp_ms);
        if self.session_start_ms == 0 || session_start > self.session_start_ms {
            self.reset(session_start);
        } else if session_start < self.session_start_ms {
            return false;
        }

        self.observed_from_ms.get_or_insert(timestamp_ms);
        self.observed_to_ms = Some(timestamp_ms);

        let Some(previous) = self.last_open_interest.replace(open_interest) else {
            return true;
        };
        let delta = open_interest - previous;
        if delta.abs() <= f64::EPSILON {
            return true;
        }

        let bin_index = (price / self.bin_size).floor() as i64;
        if !self.bins.contains_key(&bin_index) && self.bins.len() >= MAX_PROFILE_BINS {
            return false;
        }

        let activity = self.bins.entry(bin_index).or_default();
        let previous_activity = activity.activity();
        if delta > 0.0 {
            activity.added += delta;
        } else {
            activity.removed += -delta;
        }
        self.total_activity += activity.activity() - previous_activity;
        self.net_change += delta;
        true
    }

    /// Replace the comparison baseline without recording activity.
    ///
    /// Aggregate callers use this when the set of fresh venue contributors changes. Otherwise a
    /// disconnected venue would be misclassified as open interest being closed at the market.
    pub fn rebase(&mut self, open_interest: f64, timestamp_ms: u64) -> bool {
        if !open_interest.is_finite()
            || open_interest <= 0.0
            || timestamp_ms == 0
            || self
                .observed_to_ms
                .is_some_and(|observed_to| timestamp_ms <= observed_to)
        {
            return false;
        }
        let session_start = self.session_start_for(timestamp_ms);
        if self.session_start_ms == 0 || session_start > self.session_start_ms {
            self.reset(session_start);
        } else if session_start < self.session_start_ms {
            return false;
        }
        self.observed_from_ms.get_or_insert(timestamp_ms);
        self.observed_to_ms = Some(timestamp_ms);
        self.last_open_interest = Some(open_interest);
        true
    }

    pub fn mark_historical_backfill_complete(&mut self) {
        self.historical_backfill_complete = true;
    }

    #[must_use]
    pub fn snapshot(&self) -> OpenInterestProfileSnapshot {
        if !self.historical_bins.is_empty() {
            let mut combined = self.clone();
            for (index, activity) in std::mem::take(&mut combined.historical_bins) {
                let bin = combined.bins.entry(index).or_default();
                bin.added += activity.added;
                bin.removed += activity.removed;
            }
            combined.total_activity = combined.bins.values().map(|b| b.activity()).sum();
            combined.net_change = combined.bins.values().map(|b| b.net()).sum();
            combined.observed_from_ms = self.historical_from_ms;
            let mut snapshot = combined.snapshot();
            snapshot.coverage = "archive_sampled_and_locally_observed".into();
            return snapshot;
        }
        let point_of_control_index = self
            .bins
            .iter()
            .filter(|(_, activity)| activity.activity() > f64::EPSILON)
            .max_by(|(left_index, left), (right_index, right)| {
                left.activity()
                    .total_cmp(&right.activity())
                    .then_with(|| right_index.cmp(left_index))
            })
            .map(|(index, _)| *index);
        let value_area = point_of_control_index.map(|poc| self.value_area_indices(poc));
        let selected = value_area
            .as_ref()
            .map_or_else(BTreeSet::new, |(indices, _, _)| indices.clone());

        OpenInterestProfileSnapshot {
            session_start: self.session_start_ms,
            observed_from: self.observed_from_ms,
            observed_to: self.observed_to_ms,
            bin_size: self.bin_size,
            value_area_pct: self.value_area_pct,
            total_open_interest_activity: self.total_activity,
            net_open_interest_change: self.net_change,
            point_of_control: point_of_control_index.map(|index| self.bin_center(index)),
            value_area_low: value_area
                .as_ref()
                .map(|(_, low, _)| self.bin_center(*low) - self.bin_size / 2.0),
            value_area_high: value_area
                .as_ref()
                .map(|(_, _, high)| self.bin_center(*high) + self.bin_size / 2.0),
            source: "aggregate_base_open_interest_and_oi_weighted_perp_price".to_string(),
            coverage: if self.historical_backfill_complete {
                "exchange_backfilled_and_live"
            } else {
                "locally_observed"
            }
            .to_string(),
            bins: self
                .bins
                .iter()
                .filter(|(_, activity)| activity.activity() > f64::EPSILON)
                .map(|(index, activity)| OpenInterestProfileBin {
                    price: self.bin_center(*index),
                    open_interest_added: activity.added,
                    open_interest_removed: activity.removed,
                    net_open_interest: activity.net(),
                    open_interest_activity: activity.activity(),
                    in_value_area: selected.contains(index),
                })
                .collect(),
        }
    }

    fn reset(&mut self, session_start_ms: u64) {
        self.historical_bins.clear();
        self.historical_from_ms = None;
        self.session_start_ms = session_start_ms;
        self.observed_from_ms = None;
        self.observed_to_ms = None;
        self.last_open_interest = None;
        self.bins.clear();
        self.total_activity = 0.0;
        self.net_change = 0.0;
        self.historical_backfill_complete = false;
    }

    /// Half-open range of completed archive minute starts before the live baseline.
    pub(crate) fn historical_bounds(&self, now: u64) -> (u64, u64) {
        let session = self.session_start_for(now);
        let cutoff = if self.session_start_ms < session {
            now
        } else {
            self.observed_from_ms.unwrap_or(now)
        };
        (session, cutoff.saturating_sub(59_999))
    }

    /// Minute-sampled history is kept separately from the higher-frequency live profile.
    /// Replacing it cannot add the same OI changes twice or reset the live comparison baseline.
    pub(crate) fn replace_historical_minutes(
        &mut self,
        moments: &[crate::domain::HistoricalMoment],
        now: u64,
    ) {
        let session = self.session_start_for(now);
        if self.session_start_ms < session {
            self.reset(session);
        }
        let cutoff = self.observed_from_ms.unwrap_or(now);
        let mut history = Self::new(self.bin_size, self.value_area_pct, self.session_start_utc);
        let mut previous = None;
        for m in moments
            .iter()
            .filter(|m| m.time >= session && m.time + 60_000 <= cutoff)
        {
            let time = m.time + 59_999;
            if previous.is_none_or(|last| time - last > 60_000) {
                history.rebase(m.weight, time);
            } else {
                history.observe(m.weighted_price / m.weight, m.weight, time);
            }
            previous = Some(time);
        }
        self.historical_bins = history.bins;
        self.historical_from_ms = history.observed_from_ms;
    }

    fn bin_center(&self, index: i64) -> f64 {
        (index as f64 + 0.5) * self.bin_size
    }

    fn value_area_indices(&self, poc: i64) -> (BTreeSet<i64>, i64, i64) {
        let target = self.total_activity * self.value_area_pct / 100.0;
        let entries: Vec<(i64, f64)> = self
            .bins
            .iter()
            .filter(|(_, activity)| activity.activity() > f64::EPSILON)
            .map(|(index, activity)| (*index, activity.activity()))
            .collect();
        let mut position = entries
            .iter()
            .position(|(index, _)| *index == poc)
            .unwrap_or_default();
        let mut low = position;
        let mut high = position;
        let mut selected = BTreeSet::from([poc]);
        let mut accumulated = entries[position].1;

        while accumulated < target && (low > 0 || high + 1 < entries.len()) {
            let lower_activity = low.checked_sub(1).map(|index| entries[index].1);
            let upper_activity = entries.get(high + 1).map(|(_, activity)| *activity);

            if upper_activity.unwrap_or(f64::NEG_INFINITY)
                > lower_activity.unwrap_or(f64::NEG_INFINITY)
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
    use super::OpenInterestProfile;
    use chrono::NaiveTime;

    fn profile() -> OpenInterestProfile {
        OpenInterestProfile::new(10.0, 70.0, NaiveTime::from_hms_opt(13, 30, 0).unwrap())
    }

    #[test]
    fn accumulates_added_and_removed_interest_by_price() {
        let mut profile = profile();
        let monday = 1_704_117_600_000;
        assert!(profile.observe(100.0, 1_000.0, monday));
        assert!(profile.observe(110.0, 1_030.0, monday + 1));
        assert!(profile.observe(110.0, 1_020.0, monday + 2));
        assert!(profile.observe(120.0, 1_025.0, monday + 3));

        let snapshot = profile.snapshot();
        assert_eq!(snapshot.total_open_interest_activity, 25.0);
        assert_eq!(snapshot.net_open_interest_change, 25.0);
        assert_eq!(snapshot.point_of_control, Some(115.0));
        let poc = snapshot.bins.iter().find(|bin| bin.price == 115.0).unwrap();
        assert_eq!(poc.open_interest_added, 30.0);
        assert_eq!(poc.open_interest_removed, 10.0);
        assert_eq!(poc.net_open_interest, 20.0);
    }

    #[test]
    fn unchanged_samples_do_not_inflate_activity() {
        let mut profile = profile();
        let monday = 1_704_117_600_000;
        assert!(profile.observe(100.0, 1_000.0, monday));
        assert!(profile.observe(110.0, 1_000.0, monday + 1));
        assert!(profile.snapshot().bins.is_empty());
    }

    #[test]
    fn opposing_changes_at_the_same_price_cancel_in_the_net_profile() {
        let mut profile = profile();
        let monday = 1_704_117_600_000;
        assert!(profile.observe(100.0, 1_000.0, monday));
        assert!(profile.observe(110.0, 1_010.0, monday + 1));
        assert!(profile.observe(110.0, 1_000.0, monday + 2));

        let snapshot = profile.snapshot();
        assert_eq!(snapshot.total_open_interest_activity, 0.0);
        assert_eq!(snapshot.net_open_interest_change, 0.0);
        assert_eq!(snapshot.point_of_control, None);
        assert!(snapshot.bins.is_empty());
    }

    #[test]
    fn resets_at_weekly_session_and_rejects_stale_samples() {
        let mut profile = profile();
        let first_week = 1_704_117_600_000;
        let next_week = first_week + 7 * 24 * 60 * 60 * 1000;
        assert!(profile.observe(100.0, 1_000.0, first_week));
        assert!(profile.observe(100.0, 1_010.0, first_week + 1));
        assert!(profile.observe(200.0, 2_000.0, next_week));
        assert!(!profile.observe(100.0, 1_005.0, first_week + 2));
        assert!(profile.snapshot().bins.is_empty());
    }

    #[test]
    fn contributor_change_rebases_without_creating_false_activity() {
        let mut profile = profile();
        let monday = 1_704_117_600_000;
        assert!(profile.observe(100.0, 1_000.0, monday));
        assert!(profile.observe(110.0, 1_010.0, monday + 1));
        assert!(profile.rebase(700.0, monday + 2));
        assert!(profile.observe(120.0, 705.0, monday + 3));

        let snapshot = profile.snapshot();
        assert_eq!(snapshot.net_open_interest_change, 15.0);
        assert_eq!(snapshot.total_open_interest_activity, 15.0);
    }
}
