use crate::math::math_utils::SegmentTree;
use crate::math::types::{MetricSource, PremiumIndex, TotalData};
use serde::Serialize;
use std::collections::BTreeMap;

fn normalize_premium(basis_bps: f64, scale_bps: f64) -> f64 {
    if !basis_bps.is_finite() || !scale_bps.is_finite() || scale_bps <= 0.0 {
        return 0.0;
    }
    (basis_bps / scale_bps).clamp(-1.0, 1.0)
}

/// Struct to hold current min/max ranges from segment trees
pub struct CurrentRanges {
    pub tape_speed_min: u64,
    pub tape_speed_max: u64,
    pub oi_min: f64,
    pub oi_max: f64,
    pub perp_imbalance_max: f64,
    pub premium_scale_bps: f64,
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
/// - `premium.normalized_score`: -1 to 1, centered on zero and scaled by a robust percentile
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
    premium_scale_bps: f64,
    #[serde(skip)]
    defer_premium_recalculation: bool,
    #[serde(skip)]
    pending_premium: BTreeMap<u64, PremiumIndex>,
    premium_scale_percentile: f64,
    premium_min_scale_bps: f64,
}

impl Default for RollingWeeklyData {
    fn default() -> Self {
        Self::new()
    }
}

impl RollingWeeklyData {
    pub fn new() -> Self {
        Self::with_premium_scale(95.0, 1.0)
    }

    pub fn with_premium_scale(percentile: f64, min_scale_bps: f64) -> Self {
        let capacity = 10080;
        Self {
            data: vec![None; capacity],
            start_index: 0,
            len: 0,
            perp_imbalance_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            tape_speed_tree: SegmentTree::new(capacity, u64::MAX, 0),
            open_interest_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            premium_scale_bps: min_scale_bps,
            defer_premium_recalculation: false,
            pending_premium: BTreeMap::new(),
            premium_scale_percentile: percentile,
            premium_min_scale_bps: min_scale_bps,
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
            premium_scale_bps: 1.0,
            defer_premium_recalculation: false,
            pending_premium: BTreeMap::new(),
            premium_scale_percentile: 95.0,
            premium_min_scale_bps: 1.0,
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

        let mut absolute_values = self
            .data
            .iter()
            .filter_map(|item| item.as_ref())
            .filter(|item| !item.price_only && item.provenance.premium.is_available())
            .map(|item| item.premium.basis_bps.abs())
            .filter(|value| value.is_finite())
            .collect::<Vec<_>>();
        absolute_values.sort_unstable_by(f64::total_cmp);

        let percentile_value = if absolute_values.is_empty() {
            0.0
        } else {
            let rank = ((self.premium_scale_percentile / 100.0) * absolute_values.len() as f64)
                .ceil() as usize;
            absolute_values[rank.saturating_sub(1).min(absolute_values.len() - 1)]
        };
        self.premium_scale_bps = percentile_value.max(self.premium_min_scale_bps);

        for item in self.data.iter_mut().filter_map(|item| item.as_mut()) {
            item.premium.normalized_score = if item.provenance.premium.is_available() {
                normalize_premium(item.premium.basis_bps, self.premium_scale_bps)
            } else {
                0.0
            };
        }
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
            item.provenance.premium = MetricSource::MarkIndexLive;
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
        // Premium uses a robust absolute percentile rather than extrema. Refresh once per
        // completed minute so a single bad tick cannot flatten the entire oscillator.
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

        if self.len < capacity {
            self.len += 1;
        } else {
            self.start_index = (self.start_index + 1) % capacity;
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
                normalize_premium(item.premium.basis_bps, self.premium_scale_bps);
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
            premium_scale_bps: self.premium_scale_bps,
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

        // Calculate relative premium
        if item.provenance.premium.is_available() {
            item.premium.normalized_score =
                normalize_premium(item.premium.basis_bps, self.premium_scale_bps);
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
        let percentile = self.premium_scale_percentile;
        let min_scale_bps = self.premium_min_scale_bps;
        *self = Self::with_premium_scale(percentile, min_scale_bps);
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

    /// Attach a synchronized live mark/index premium observation to an existing candle, or retain
    /// it briefly until that candle is finalized by the trade builder.
    pub fn update_premium_for_candle(
        &mut self,
        candle_open_time: u64,
        basis_bps: f64,
        mark_price: f64,
        index_price: f64,
    ) -> Option<PremiumIndex> {
        if !basis_bps.is_finite() || mark_price <= 0.0 || index_price <= 0.0 {
            return None;
        }

        for offset in 0..self.len {
            let idx = (self.start_index + self.len - 1 - offset) % self.data.len();
            let Some(item) = self.data[idx].as_mut() else {
                continue;
            };
            if item.candle_open_time == candle_open_time {
                item.premium = PremiumIndex {
                    basis_bps,
                    normalized_score: normalize_premium(basis_bps, self.premium_scale_bps),
                    mark_price,
                    index_price,
                };
                item.provenance.premium = MetricSource::MarkIndexLive;
                return Some(item.premium);
            }
            if item.candle_open_time < candle_open_time {
                break;
            }
        }
        let premium = PremiumIndex {
            basis_bps,
            normalized_score: normalize_premium(basis_bps, self.premium_scale_bps),
            mark_price,
            index_price,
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
        PremiumIndex, SpotPressure, TapeSpeed, TotalData,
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
        provenance.premium = MetricSource::PremiumIndexHistory;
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
            premium: PremiumIndex {
                basis_bps: premium_basis_bps,
                ..PremiumIndex::default()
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
        let mut premium_abs = Vec::new();

        for item in &data {
            perp_max = perp_max.max(item.imbalance.perp_imbalance.abs());
            ts_min = ts_min.min(item.tape.number_of_trades);
            ts_max = ts_max.max(item.tape.number_of_trades);
            oi_min = oi_min.min(item.imbalance.open_interest);
            oi_max = oi_max.max(item.imbalance.open_interest);
            premium_abs.push(item.premium.basis_bps.abs());
        }
        premium_abs.sort_unstable_by(f64::total_cmp);
        let rank = ((0.95 * premium_abs.len() as f64).ceil() as usize)
            .saturating_sub(1)
            .min(premium_abs.len() - 1);
        let premium_scale = premium_abs[rank].max(1.0);

        for item in &data {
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
            let expected_premium = normalize_premium(item.premium.basis_bps, premium_scale);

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
        assert_eq!(empty_ranges.premium_scale_bps, 1.0);

        buffer.push(make_total_data(2, 42, -250.0, 109_000.0, 1.001));
        let live_ranges = buffer.get_current_ranges();
        assert_eq!(live_ranges.tape_speed_max, 42);
        assert_eq!(live_ranges.oi_min, 109_000.0);
        assert_eq!(live_ranges.perp_imbalance_max, 250.0);
        assert_eq!(live_ranges.premium_scale_bps, 1.001);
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
            .update_premium_for_candle(time, -4.25, 99_957.5, 100_000.0)
            .expect("valid live observation");
        assert_eq!(observed.basis_bps, -4.25);

        let mut finalized = make_total_data(time, 100, 50.0, 109_000.0, 0.0);
        finalized.premium = PremiumIndex::default();
        finalized.provenance.premium = MetricSource::Unavailable;
        let _ = buffer.push(finalized);

        let rows = buffer.get_all_data();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].premium.basis_bps, -4.25);
        assert_eq!(rows[0].premium.mark_price, 99_957.5);
        assert_eq!(rows[0].provenance.premium, MetricSource::MarkIndexLive);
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
