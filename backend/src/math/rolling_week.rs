use crate::math::math_utils::SegmentTree;
use crate::math::types::{MetricSource, TotalData, UsdPremium};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

fn percentile_score(sorted_values: &[f64], value: f64, minimum_samples: usize) -> f64 {
    if !value.is_finite() || sorted_values.len() < minimum_samples || sorted_values.len() < 2 {
        return 0.0;
    }
    let below = sorted_values.partition_point(|candidate| *candidate < value);
    let at_or_below = sorted_values.partition_point(|candidate| *candidate <= value);
    let mid_rank = (below as f64 + at_or_below.saturating_sub(1) as f64) / 2.0;
    (2.0 * mid_rank / (sorted_values.len() - 1) as f64 - 1.0).clamp(-1.0, 1.0)
}

fn insert_sorted(values: &mut Vec<f64>, value: f64) {
    let index = values.partition_point(|candidate| *candidate <= value);
    values.insert(index, value);
}

fn remove_sorted(values: &mut Vec<f64>, value: f64) {
    let index = values.partition_point(|candidate| *candidate < value);
    if values
        .get(index)
        .is_some_and(|candidate| *candidate == value)
    {
        values.remove(index);
    }
}

/// Struct to hold current min/max ranges from segment trees
pub struct CurrentRanges {
    pub tape_speed_min: u64,
    pub tape_speed_max: u64,
    pub oi_min: f64,
    pub oi_max: f64,
    pub perp_imbalance_max: f64,
    pub usd_premium_window_minutes: usize,
    pub usd_premium_min_samples: usize,
}

/// RollingWeeklyData maintains a circular buffer of trading data for the last week.
///
/// # Architecture
/// - Uses a circular buffer with 10,080 slots (7 days * 24 hours * 60 minutes)
/// - Maintains segment trees for O(log n) min/max queries on key metrics
/// - Automatically recalculates relative values when extremes change
///
/// # Relative Value Calculations
/// - `relative_tape_speed`: 0-100 scale, (value - min) / (max - min) * 100
/// - `relative_perp_imbalance`: -1 to 1 scale, preserves sign, normalized by max absolute value
/// - `relative_open_interest`: 0-100 scale, (value - min) / (max - min) * 100
/// - `premium.normalized_score`: -1 to 1 causal rank in the trailing USD-premium window
///
/// # Important Behaviors
/// - When pushing data with same candle_open_time, updates in-place instead of creating duplicate
/// - Returns true from push() when relative values need recalculation (extremes changed)
/// - Handles edge case where old extremes are pushed out of the buffer

#[derive(Debug, Clone, Serialize)]
pub struct RollingWeeklyData {
    data: Vec<Option<TotalData>>,
    start_index: usize,
    len: usize,
    #[serde(skip)]
    perp_imbalance_tree: SegmentTree<f64>,
    #[serde(skip)]
    tape_speed_tree: SegmentTree<u64>,
    #[serde(skip)]
    open_interest_tree: SegmentTree<f64>,
    #[serde(skip)]
    defer_premium_recalculation: bool,
    #[serde(skip)]
    pending_premium: BTreeMap<u64, UsdPremium>,
    usd_premium_window_minutes: usize,
    usd_premium_min_samples: usize,
}

impl Default for RollingWeeklyData {
    fn default() -> Self {
        Self::new()
    }
}

impl RollingWeeklyData {
    pub fn new() -> Self {
        Self::with_premium_distribution(5 * 24 * 60, 20)
    }

    pub fn with_premium_distribution(window_minutes: usize, minimum_samples: usize) -> Self {
        let capacity = 10080;
        Self {
            data: vec![None; capacity],
            start_index: 0,
            len: 0,
            perp_imbalance_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            tape_speed_tree: SegmentTree::new(capacity, u64::MAX, 0),
            open_interest_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            defer_premium_recalculation: false,
            pending_premium: BTreeMap::new(),
            usd_premium_window_minutes: window_minutes,
            usd_premium_min_samples: minimum_samples,
        }
    }

    #[cfg(test)]
    fn with_capacity_for_test(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity must be non-zero");
        Self {
            data: vec![None; capacity],
            start_index: 0,
            len: 0,
            perp_imbalance_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            tape_speed_tree: SegmentTree::new(capacity, u64::MAX, 0),
            open_interest_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            defer_premium_recalculation: false,
            pending_premium: BTreeMap::new(),
            usd_premium_window_minutes: 5 * 24 * 60,
            usd_premium_min_samples: 2,
        }
    }

    fn recalc_perp_relative(&mut self) {
        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            if !item_opt.provenance.perp_imbalance.is_available() {
                item_opt.imbalance.relative_perp_imbalance = 0.0;
                continue;
            }
            item_opt.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
                // Preserve sign, normalize to -1 to 1 range
                item_opt.imbalance.perp_imbalance / global_perp_max
            } else {
                0.0
            };
        }
    }

    fn recalc_open_interest_relative(&mut self) {
        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            if !item_opt.provenance.open_interest.is_available() {
                item_opt.imbalance.relative_open_interest = 0.0;
                continue;
            }
            if oi_max > oi_min {
                // 0 when at min, 100 when at max
                item_opt.imbalance.relative_open_interest =
                    (item_opt.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
            } else {
                item_opt.imbalance.relative_open_interest = 50.0; // Default to middle if no range
            }
        }
    }

    fn recalc_tape_relative(&mut self) {
        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            if !item_opt.provenance.tape_speed.is_available() {
                item_opt.tape.relative_tape_speed = 0.0;
                continue;
            }
            if ts_max > ts_min {
                item_opt.tape.relative_tape_speed =
                    ((item_opt.tape.number_of_trades.saturating_sub(ts_min)) as f64)
                        / ((ts_max - ts_min) as f64)
                        * 100.0;
            } else {
                // When all values are the same, show 50% instead of 0
                item_opt.tape.relative_tape_speed = 50.0;
            }
        }
    }

    fn recalc_premium_relative(&mut self) {
        if self.defer_premium_recalculation {
            return;
        }

        let rows = (0..self.len)
            .filter_map(|offset| {
                let index = (self.start_index + offset) % self.data.len();
                self.data[index].as_ref().map(|item| {
                    (
                        index,
                        item.candle_open_time,
                        item.premium.basis_bps,
                        !item.price_only && item.provenance.premium.is_available(),
                    )
                })
            })
            .collect::<Vec<_>>();
        let window_seconds = (self.usd_premium_window_minutes as u64).saturating_mul(60);
        let mut window = VecDeque::<(u64, f64)>::new();
        let mut sorted = Vec::<f64>::new();
        let mut scores = Vec::with_capacity(rows.len());

        for (index, timestamp, basis_bps, available) in rows {
            let earliest = timestamp.saturating_sub(window_seconds);
            while window.front().is_some_and(|(time, _)| *time < earliest) {
                if let Some((_, expired)) = window.pop_front() {
                    remove_sorted(&mut sorted, expired);
                }
            }
            let score = if available && basis_bps.is_finite() {
                window.push_back((timestamp, basis_bps));
                insert_sorted(&mut sorted, basis_bps);
                percentile_score(&sorted, basis_bps, self.usd_premium_min_samples)
            } else {
                0.0
            };
            scores.push((index, score));
        }

        for (index, score) in scores {
            if let Some(item) = self.data[index].as_mut() {
                item.premium.normalized_score = score;
            }
        }
    }

    fn premium_score_for(&self, candle_open_time: u64, basis_bps: f64) -> f64 {
        let window_seconds = (self.usd_premium_window_minutes as u64).saturating_mul(60);
        let earliest = candle_open_time.saturating_sub(window_seconds);
        let mut values = self
            .get_all_data()
            .into_iter()
            .filter(|item| {
                item.candle_open_time >= earliest
                    && item.candle_open_time < candle_open_time
                    && !item.price_only
                    && item.provenance.premium.is_available()
                    && item.premium.basis_bps.is_finite()
            })
            .map(|item| item.premium.basis_bps)
            .collect::<Vec<_>>();
        values.push(basis_bps);
        values.sort_unstable_by(f64::total_cmp);
        percentile_score(&values, basis_bps, self.usd_premium_min_samples)
    }

    /// Push a new data point into the buffer.
    ///
    /// Returns `true` if relative values were recalculated (extremes changed),
    /// which signals that relative updates should be broadcast to frontend.
    pub fn push(&mut self, mut item: TotalData) -> bool {
        if item.price_only {
            return self.push_price_only(item);
        }

        if let Some(premium) = self.pending_premium.remove(&item.candle_open_time) {
            item.premium = premium;
            item.provenance.premium = MetricSource::UsdPremiumLive;
        }

        let mut recalculated = false;
        // Check if this is an update to the most recent candle
        if self.len > 0 {
            let last_idx = (self.start_index + self.len - 1) % self.data.len();
            if let Some(last_item) = &self.data[last_idx] {
                if last_item.candle_open_time == item.candle_open_time {
                    // Same candle - just update it instead of pushing a new one
                    self.update_last(item);
                    return false; // No recalculation needed for updates
                }
            }
        }

        let capacity = self.data.len();
        let index = (self.start_index + self.len) % capacity;

        if let Some(old_item) = &self.data[index] {
            item.cumulative_perp_volume_delta -= old_item.imbalance.perp_volume_delta;
            item.cumulative_spot_volume_delta -= old_item.imbalance.spot_volume_delta;
        }

        let (old_perp_max, old_perp_max_idx) = self.perp_imbalance_tree.query_max();
        let (old_tape_min, old_tape_min_idx) = self.tape_speed_tree.query_min();
        let (old_tape_max, old_tape_max_idx) = self.tape_speed_tree.query_max();
        let (old_oi_min, old_oi_min_idx) = self.open_interest_tree.query_min();
        let (old_oi_max, old_oi_max_idx) = self.open_interest_tree.query_max();

        let overwriting = self.len == capacity;
        let old_perp_extreme = overwriting && index == old_perp_max_idx;
        let old_tape_extreme =
            overwriting && (index == old_tape_min_idx || index == old_tape_max_idx);
        let old_oi_extreme = overwriting && (index == old_oi_min_idx || index == old_oi_max_idx);

        let has_perp = item.provenance.perp_imbalance.is_available();
        let has_tape = item.provenance.tape_speed.is_available();
        let has_oi = item.provenance.open_interest.is_available();
        let has_premium = item.provenance.premium.is_available();
        let new_perp_value = item.imbalance.perp_imbalance.abs();
        let new_tape_value = item.tape.number_of_trades;
        let new_oi_value = item.imbalance.open_interest;

        let new_perp_extreme = has_perp && new_perp_value > old_perp_max;
        let new_tape_extreme =
            has_tape && (new_tape_value < old_tape_min || new_tape_value > old_tape_max);
        let new_oi_extreme = has_oi && (new_oi_value < old_oi_min || new_oi_value > old_oi_max);

        self.data[index] = Some(item.clone());

        if has_perp {
            self.perp_imbalance_tree.update(index, new_perp_value);
        } else {
            self.perp_imbalance_tree.clear(index);
        }
        if has_tape {
            self.tape_speed_tree.update(index, new_tape_value);
        } else {
            self.tape_speed_tree.clear(index);
        }
        if has_oi {
            self.open_interest_tree.update(index, new_oi_value);
        } else {
            self.open_interest_tree.clear(index);
        }

        if self.len < capacity {
            self.len += 1;
        } else {
            self.start_index = (self.start_index + 1) % capacity;
        }

        if old_perp_extreme || new_perp_extreme {
            self.recalc_perp_relative();
            recalculated = true;
        }
        if old_tape_extreme || new_tape_extreme {
            self.recalc_tape_relative();
            recalculated = true;
        }
        if old_oi_extreme || new_oi_extreme {
            self.recalc_open_interest_relative();
            recalculated = true;
        }
        // USD premium is ranked causally against its trailing window. Refresh completed rows once
        // per minute; live observations use the same rank calculation without rewriting history.
        self.recalc_premium_relative();
        recalculated |= has_premium || overwriting;

        if let Some(stored) = self.data[index].as_mut() {
            if has_perp && !old_perp_extreme && !new_perp_extreme {
                let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
                stored.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
                    stored.imbalance.perp_imbalance / global_perp_max
                } else {
                    0.0
                };
            }
            if has_oi && !old_oi_extreme && !new_oi_extreme {
                let (oi_min, _) = self.open_interest_tree.query_min();
                let (oi_max, _) = self.open_interest_tree.query_max();
                stored.imbalance.relative_open_interest = if oi_max > oi_min {
                    (stored.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0
                } else {
                    50.0
                };
            }
            if has_tape && !old_tape_extreme && !new_tape_extreme {
                let (ts_min, _) = self.tape_speed_tree.query_min();
                let (ts_max, _) = self.tape_speed_tree.query_max();
                stored.tape.relative_tape_speed = if ts_max > ts_min {
                    (stored.tape.number_of_trades.saturating_sub(ts_min) as f64)
                        / ((ts_max - ts_min) as f64)
                        * 100.0
                } else {
                    50.0
                };
            }
        }

        recalculated
    }

    fn push_price_only(&mut self, item: TotalData) -> bool {
        if self.len > 0 {
            let last_idx = (self.start_index + self.len - 1) % self.data.len();
            if self.data[last_idx]
                .as_ref()
                .is_some_and(|last| last.candle_open_time == item.candle_open_time)
            {
                self.data[last_idx] = Some(item);
                return false;
            }
        }

        let capacity = self.data.len();
        let index = (self.start_index + self.len) % capacity;
        let replaced_metrics = self.data[index]
            .as_ref()
            .is_some_and(|existing| !existing.price_only);
        self.data[index] = Some(item);
        self.perp_imbalance_tree.clear(index);
        self.tape_speed_tree.clear(index);
        self.open_interest_tree.clear(index);

        if self.len < capacity {
            self.len += 1;
        } else {
            self.start_index = (self.start_index + 1) % capacity;
        }

        if replaced_metrics {
            self.recalc_perp_relative();
            self.recalc_tape_relative();
            self.recalc_open_interest_relative();
            self.recalc_premium_relative();
        }
        replaced_metrics
    }

    fn update_last(&mut self, mut item: TotalData) {
        if self.len == 0 {
            return;
        }

        let idx = (self.start_index + self.len - 1) % self.data.len();
        if !item.provenance.premium.is_available() {
            if let Some(existing) = self.data[idx].as_ref() {
                item.premium = existing.premium;
                item.provenance.premium = existing.provenance.premium;
            }
        }

        let (old_perp_max, old_perp_max_idx) = self.perp_imbalance_tree.query_max();
        let (old_tape_min, old_tape_min_idx) = self.tape_speed_tree.query_min();
        let (old_tape_max, old_tape_max_idx) = self.tape_speed_tree.query_max();
        let (old_oi_min, old_oi_min_idx) = self.open_interest_tree.query_min();
        let (old_oi_max, old_oi_max_idx) = self.open_interest_tree.query_max();

        let old_perp_extreme = idx == old_perp_max_idx;
        let old_tape_extreme = idx == old_tape_min_idx || idx == old_tape_max_idx;
        let old_oi_extreme = idx == old_oi_min_idx || idx == old_oi_max_idx;

        let has_perp = item.provenance.perp_imbalance.is_available();
        let has_tape = item.provenance.tape_speed.is_available();
        let has_oi = item.provenance.open_interest.is_available();
        let has_premium = item.provenance.premium.is_available();
        let new_perp_value = item.imbalance.perp_imbalance.abs();
        let new_tape_value = item.tape.number_of_trades;
        let new_oi_value = item.imbalance.open_interest;

        let new_perp_extreme = has_perp && new_perp_value > old_perp_max;
        let new_tape_extreme =
            has_tape && (new_tape_value < old_tape_min || new_tape_value > old_tape_max);
        let new_oi_extreme = has_oi && (new_oi_value < old_oi_min || new_oi_value > old_oi_max);
        if has_premium {
            item.premium.normalized_score =
                self.premium_score_for(item.candle_open_time, item.premium.basis_bps);
        }

        // Update the data
        self.data[idx] = Some(item.clone());

        // Update segment trees
        if has_perp {
            self.perp_imbalance_tree.update(idx, new_perp_value);
        } else {
            self.perp_imbalance_tree.clear(idx);
        }
        if has_tape {
            self.tape_speed_tree.update(idx, new_tape_value);
        } else {
            self.tape_speed_tree.clear(idx);
        }
        if has_oi {
            self.open_interest_tree.update(idx, new_oi_value);
        } else {
            self.open_interest_tree.clear(idx);
        }

        if old_perp_extreme || new_perp_extreme {
            self.recalc_perp_relative();
        }
        if old_tape_extreme || new_tape_extreme {
            self.recalc_tape_relative();
        }
        if old_oi_extreme || new_oi_extreme {
            self.recalc_open_interest_relative();
        }

        if let Some(stored) = self.data[idx].as_mut() {
            if has_perp && !old_perp_extreme && !new_perp_extreme {
                let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
                stored.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
                    stored.imbalance.perp_imbalance / global_perp_max
                } else {
                    0.0
                };
            }
            if has_oi && !old_oi_extreme && !new_oi_extreme {
                let (oi_min, _) = self.open_interest_tree.query_min();
                let (oi_max, _) = self.open_interest_tree.query_max();
                stored.imbalance.relative_open_interest = if oi_max > oi_min {
                    (stored.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0
                } else {
                    50.0
                };
            }
            if has_tape && !old_tape_extreme && !new_tape_extreme {
                let (ts_min, _) = self.tape_speed_tree.query_min();
                let (ts_max, _) = self.tape_speed_tree.query_max();
                stored.tape.relative_tape_speed = if ts_max > ts_min {
                    (stored.tape.number_of_trades.saturating_sub(ts_min) as f64)
                        / ((ts_max - ts_min) as f64)
                        * 100.0
                } else {
                    50.0
                };
            }
        }
    }
    /// Get current min/max ranges from segment trees for frontend calculation
    pub fn get_current_ranges(&self) -> CurrentRanges {
        // Tape speed min is always 0 (no trades at candle open)
        let (ts_max, _) = self.tape_speed_tree.query_max();
        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        let (perp_max, _) = self.perp_imbalance_tree.query_max();

        CurrentRanges {
            tape_speed_min: 0, // Always 0 for tape speed
            tape_speed_max: ts_max,
            oi_min: if oi_min.is_finite() { oi_min } else { 0.0 },
            oi_max: if oi_max.is_finite() { oi_max } else { 0.0 },
            perp_imbalance_max: if perp_max.is_finite() { perp_max } else { 0.0 },
            usd_premium_window_minutes: self.usd_premium_window_minutes,
            usd_premium_min_samples: self.usd_premium_min_samples,
        }
    }

    /// Calculate relative values for a given TotalData without modifying the buffer
    pub fn calculate_relative_values(&self, mut item: TotalData) -> TotalData {
        // Calculate relative perp imbalance
        if item.provenance.perp_imbalance.is_available() {
            let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
            item.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
                item.imbalance.perp_imbalance / global_perp_max
            } else {
                0.0
            };
        }

        // Calculate relative open interest
        if item.provenance.open_interest.is_available() {
            let (oi_min, _) = self.open_interest_tree.query_min();
            let (oi_max, _) = self.open_interest_tree.query_max();
            if oi_max > oi_min {
                item.imbalance.relative_open_interest =
                    (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
            } else {
                item.imbalance.relative_open_interest = 50.0;
            }
        }

        // Calculate relative tape speed - consider current value in calculation
        if item.provenance.tape_speed.is_available() {
            let (ts_min, _) = self.tape_speed_tree.query_min();
            let (ts_max, _) = self.tape_speed_tree.query_max();
            let effective_min = ts_min.min(item.tape.number_of_trades);
            let effective_max = ts_max.max(item.tape.number_of_trades);

            if effective_max > effective_min {
                item.tape.relative_tape_speed =
                    ((item.tape.number_of_trades.saturating_sub(effective_min)) as f64)
                        / ((effective_max - effective_min) as f64)
                        * 100.0;
            } else {
                item.tape.relative_tape_speed = 50.0;
            }
        }

        // Calculate the causal USD-premium percentile score.
        if item.provenance.premium.is_available() {
            item.premium.normalized_score =
                self.premium_score_for(item.candle_open_time, item.premium.basis_bps);
        }

        item
    }

    pub fn get_all_data(&self) -> Vec<TotalData> {
        let mut result = Vec::with_capacity(self.len);
        for i in 0..self.len {
            let idx = (self.start_index + i) % self.data.len();
            if let Some(data) = &self.data[idx] {
                result.push(data.clone());
            }
        }
        result
    }

    /// Atomically rebuild the logical history from a sorted, provenance-resolved snapshot.
    /// This keeps startup/reconnect enrichment idempotent instead of appending older rows after
    /// newer live data.
    pub fn replace_all(&mut self, mut rows: Vec<TotalData>) {
        rows.sort_unstable_by_key(|row| row.candle_open_time);
        rows.dedup_by_key(|row| row.candle_open_time);
        let window_minutes = self.usd_premium_window_minutes;
        let minimum_samples = self.usd_premium_min_samples;
        *self = Self::with_premium_distribution(window_minutes, minimum_samples);
        self.defer_premium_recalculation = true;
        for row in rows {
            let _ = self.push(row);
        }
        self.defer_premium_recalculation = false;
        self.recalc_premium_relative();
    }

    /// Get all unique candles from the buffer, deduplicated by candle_open_time.
    /// Used when sending historical data to newly connected frontend clients.
    pub fn get_deduplicated_candles(&self) -> Vec<TotalData> {
        // Use BTreeMap to maintain order and deduplicate by candle_open_time
        let mut candles: BTreeMap<u64, TotalData> = BTreeMap::new();

        for i in 0..self.len {
            let idx = (self.start_index + i) % self.data.len();
            if let Some(data) = &self.data[idx] {
                // Insert or update - BTreeMap will keep the last value for each key
                let _ = candles.insert(data.candle_open_time, data.clone());
            }
        }

        // Return values in order (BTreeMap maintains sorted order)
        candles.into_values().collect()
    }

    /// Update open interest for a specific candle without violating buffer invariants.
    /// Returns true if relative values were recalculated.
    pub fn update_open_interest_for_candle(
        &mut self,
        candle_open_time: u64,
        open_interest: f64,
    ) -> bool {
        if self.len == 0 {
            return false;
        }

        let mut target_idx = None;

        for offset in 0..self.len {
            let idx = (self.start_index + self.len - 1 - offset) % self.data.len();
            if let Some(data) = &self.data[idx] {
                if data.candle_open_time == candle_open_time {
                    target_idx = Some(idx);
                    break;
                }
                if data.candle_open_time < candle_open_time {
                    break;
                }
            }
        }

        let idx = match target_idx {
            Some(idx) => idx,
            None => return false,
        };

        let (oi_min, oi_min_idx) = self.open_interest_tree.query_min();
        let (oi_max, oi_max_idx) = self.open_interest_tree.query_max();
        let old_was_extreme = idx == oi_min_idx || idx == oi_max_idx;
        let new_is_extreme = open_interest < oi_min || open_interest > oi_max;

        if let Some(item) = self.data[idx].as_mut() {
            item.imbalance.open_interest = open_interest;
            item.provenance.open_interest = MetricSource::LiveStream;
        }

        self.open_interest_tree.update(idx, open_interest);

        let mut recalculated = false;
        if old_was_extreme || new_is_extreme {
            self.recalc_open_interest_relative();
            recalculated = true;
        } else if let Some(item) = self.data[idx].as_mut() {
            let (new_min, _) = self.open_interest_tree.query_min();
            let (new_max, _) = self.open_interest_tree.query_max();
            item.imbalance.relative_open_interest = if new_max > new_min {
                (open_interest - new_min) / (new_max - new_min) * 100.0
            } else {
                50.0
            };
        }

        recalculated
    }

    /// Attach a synchronized live Binance-perpetual/Bitstamp-spot observation to an existing candle, or retain
    /// it briefly until that candle is finalized by the trade builder.
    pub fn update_usd_premium_for_candle(
        &mut self,
        candle_open_time: u64,
        basis_bps: f64,
        perp_price: f64,
        usd_spot_price: f64,
    ) -> Option<UsdPremium> {
        if !basis_bps.is_finite() || perp_price <= 0.0 || usd_spot_price <= 0.0 {
            return None;
        }

        let normalized_score = self.premium_score_for(candle_open_time, basis_bps);

        for offset in 0..self.len {
            let idx = (self.start_index + self.len - 1 - offset) % self.data.len();
            let Some(item) = self.data[idx].as_mut() else {
                continue;
            };
            if item.candle_open_time == candle_open_time {
                item.premium = UsdPremium {
                    basis_bps,
                    normalized_score,
                    perp_price,
                    usd_spot_price,
                };
                item.provenance.premium = MetricSource::UsdPremiumLive;
                return Some(item.premium);
            }
            if item.candle_open_time < candle_open_time {
                break;
            }
        }
        let premium = UsdPremium {
            basis_bps,
            normalized_score,
            perp_price,
            usd_spot_price,
        };
        let _ = self.pending_premium.insert(candle_open_time, premium);
        while self.pending_premium.len() > 4 {
            let Some(oldest) = self.pending_premium.keys().next().copied() else {
                break;
            };
            let _ = self.pending_premium.remove(&oldest);
        }
        Some(premium)
    }

    /// Get the current number of items in the buffer
    pub fn len(&self) -> usize {
        self.len
    }

    /// Get the capacity of the buffer
    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    /// Check if the buffer is empty
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::types::{
        BookBalance, Candle, DataProvenance, DeviationBand, LiquidationDelta, PerpImbalance,
        SpotPressure, TapeSpeed, TotalData, UsdPremium,
    };
    use proptest::prelude::*;

    const EPSILON: f64 = 1e-6;

    fn make_total_data(
        candle_open_time: u64,
        tape_trades: u64,
        perp_imbalance: f64,
        open_interest: f64,
        premium_basis_bps: f64,
    ) -> TotalData {
        let spot_close = 100.0;
        let close = spot_close;
        let mut provenance = DataProvenance::live();
        provenance.premium = MetricSource::UsdPremiumHistory;
        TotalData {
            candle_open_time,
            current_time: candle_open_time,
            candle: Candle {
                open: close,
                high: close,
                low: close,
                close,
                volume: 0.0,
                spot_close,
            },
            bands: DeviationBand {
                vwap: 0.0,
                std: 0.0,
                outer_upper: 0.0,
                outer_lower: 0.0,
                inner_upper: 0.0,
                inner_lower: 0.0,
            },
            tape: TapeSpeed {
                number_of_trades: tape_trades,
                relative_tape_speed: 0.0,
            },
            imbalance: PerpImbalance {
                perp_imbalance,
                relative_perp_imbalance: 0.0,
                open_interest,
                relative_open_interest: 0.0,
                perp_volume_delta: 0.0,
                spot_volume_delta: 0.0,
            },
            premium: UsdPremium {
                basis_bps: premium_basis_bps,
                perp_price: close * (1.0 + premium_basis_bps / 10_000.0),
                usd_spot_price: close,
                ..UsdPremium::default()
            },
            spot_pressure: SpotPressure::default(),
            book_balance: BookBalance::default(),
            liquidations: LiquidationDelta::default(),
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            provenance,
            price_only: false,
        }
    }

    fn assert_relative_consistency(buffer: &RollingWeeklyData) {
        let data = buffer.get_all_data();
        if data.is_empty() {
            return;
        }

        let mut perp_max = 0.0f64;
        let mut ts_min = u64::MAX;
        let mut ts_max = 0u64;
        let mut oi_min = f64::INFINITY;
        let mut oi_max = -f64::INFINITY;

        for item in &data {
            perp_max = perp_max.max(item.imbalance.perp_imbalance.abs());
            ts_min = ts_min.min(item.tape.number_of_trades);
            ts_max = ts_max.max(item.tape.number_of_trades);
            oi_min = oi_min.min(item.imbalance.open_interest);
            oi_max = oi_max.max(item.imbalance.open_interest);
        }

        for (index, item) in data.iter().enumerate() {
            let expected_perp = if perp_max != 0.0 {
                item.imbalance.perp_imbalance / perp_max
            } else {
                0.0
            };
            let expected_open_interest = if oi_max > oi_min {
                (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0
            } else {
                50.0
            };
            let expected_tape = if ts_max > ts_min {
                (item.tape.number_of_trades.saturating_sub(ts_min) as f64)
                    / ((ts_max - ts_min) as f64)
                    * 100.0
            } else {
                50.0
            };
            let mut premium_window = data[..=index]
                .iter()
                .map(|row| row.premium.basis_bps)
                .collect::<Vec<_>>();
            premium_window.sort_unstable_by(f64::total_cmp);
            let expected_premium = percentile_score(&premium_window, item.premium.basis_bps, 2);

            assert!(
                (item.imbalance.relative_perp_imbalance - expected_perp).abs() <= EPSILON,
                "perp imbalance out of range"
            );
            assert!(
                (item.imbalance.relative_open_interest - expected_open_interest).abs() <= EPSILON,
                "open interest out of range"
            );
            assert!(
                (item.tape.relative_tape_speed - expected_tape).abs() <= EPSILON,
                "tape speed out of range"
            );
            assert!(
                (item.premium.normalized_score - expected_premium).abs() <= EPSILON,
                "premium out of range"
            );
        }
    }

    #[test]
    fn price_only_history_does_not_contaminate_indicator_ranges() {
        let mut buffer = RollingWeeklyData::new();
        let mut price_only = make_total_data(1, 9_999, 50_000_000.0, 1.0, 1.5);
        price_only.price_only = true;
        buffer.push(price_only);

        let empty_ranges = buffer.get_current_ranges();
        assert_eq!(empty_ranges.tape_speed_max, 0);
        assert_eq!(empty_ranges.oi_min, 0.0);
        assert_eq!(empty_ranges.perp_imbalance_max, 0.0);
        assert_eq!(empty_ranges.usd_premium_window_minutes, 5 * 24 * 60);
        assert_eq!(empty_ranges.usd_premium_min_samples, 20);

        buffer.push(make_total_data(2, 42, -250.0, 109_000.0, 1.001));
        let live_ranges = buffer.get_current_ranges();
        assert_eq!(live_ranges.tape_speed_max, 42);
        assert_eq!(live_ranges.oi_min, 109_000.0);
        assert_eq!(live_ranges.perp_imbalance_max, 250.0);
        assert_eq!(live_ranges.usd_premium_window_minutes, 5 * 24 * 60);
    }

    #[test]
    fn unavailable_field_provenance_excludes_only_that_metric_from_ranges() {
        let mut buffer = RollingWeeklyData::new();
        let mut partial = make_total_data(1, 10, 100.0, 0.0, 1.0);
        partial.provenance.open_interest = crate::math::types::MetricSource::Unavailable;
        buffer.push(partial);
        let ranges = buffer.get_current_ranges();
        assert_eq!(ranges.tape_speed_max, 10);
        assert_eq!(ranges.oi_min, 0.0);
        assert_eq!(ranges.oi_max, 0.0);

        buffer.push(make_total_data(61, 20, 200.0, 12_500.0, 1.001));
        let ranges = buffer.get_current_ranges();
        assert_eq!(ranges.oi_min, 12_500.0);
        assert_eq!(ranges.oi_max, 12_500.0);
    }

    #[test]
    fn live_premium_is_retained_until_its_candle_is_finalized() {
        let mut buffer = RollingWeeklyData::new();
        let time = 1_700_000_000;
        let observed = buffer
            .update_usd_premium_for_candle(time, -4.25, 99_957.5, 100_000.0)
            .expect("valid live observation");
        assert_eq!(observed.basis_bps, -4.25);

        let mut finalized = make_total_data(time, 100, 50.0, 109_000.0, 0.0);
        finalized.premium = UsdPremium::default();
        finalized.provenance.premium = MetricSource::Unavailable;
        let _ = buffer.push(finalized);

        let rows = buffer.get_all_data();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].premium.basis_bps, -4.25);
        assert_eq!(rows[0].premium.perp_price, 99_957.5);
        assert_eq!(rows[0].premium.usd_spot_price, 100_000.0);
        assert_eq!(rows[0].provenance.premium, MetricSource::UsdPremiumLive);
    }

    #[test]
    fn usd_premium_scores_are_causal_empirical_percentiles() {
        let mut buffer = RollingWeeklyData::with_premium_distribution(5 * 24 * 60, 2);
        let base = 1_700_000_000;
        let _ = buffer.push(make_total_data(base, 1, 0.0, 1.0, 0.0));
        let _ = buffer.push(make_total_data(base + 60, 1, 0.0, 1.0, 10.0));
        let _ = buffer.push(make_total_data(base + 120, 1, 0.0, 1.0, 5.0));
        let rows = buffer.get_all_data();

        assert_eq!(rows[0].premium.normalized_score, 0.0);
        assert_eq!(rows[1].premium.normalized_score, 1.0);
        assert_eq!(rows[2].premium.normalized_score, 0.0);
    }

    proptest! {
        #[test]
        fn prop_relative_values_match_extremes(
            series in prop::collection::vec(
                (0u64..5000, -10000.0f64..10000.0, 0.0f64..50000.0, -100.0f64..100.0f64),
                1..64
            )
        ) {
            let mut buffer = RollingWeeklyData::with_capacity_for_test(8);
            let base_time = 1_700_000_000_000u64;
            for (idx, (tape, perp, oi, premium_basis_bps)) in series.iter().enumerate() {
                let item = make_total_data(
                    base_time + (idx as u64) * 60_000,
                    *tape,
                    *perp,
                    *oi,
                    *premium_basis_bps,
                );
                let _ = buffer.push(item);
            }

            assert_relative_consistency(&buffer);
        }

        #[test]
        fn prop_open_interest_update_recalculates(
            series in prop::collection::vec(
                (0u64..5000, -10000.0f64..10000.0, 0.0f64..50000.0, -100.0f64..100.0f64),
                1..64
            ),
            updated_oi in 0.0f64..50000.0,
        ) {
            let mut buffer = RollingWeeklyData::with_capacity_for_test(8);
            let base_time = 1_700_000_000_000u64;
            for (idx, (tape, perp, oi, premium_basis_bps)) in series.iter().enumerate() {
                let item = make_total_data(
                    base_time + (idx as u64) * 60_000,
                    *tape,
                    *perp,
                    *oi,
                    *premium_basis_bps,
                );
                let _ = buffer.push(item);
            }

            let data = buffer.get_all_data();
            if let Some(target) = data.last() {
                let _ = buffer.update_open_interest_for_candle(target.candle_open_time, updated_oi);
            }

            assert_relative_consistency(&buffer);
        }
    }
}
