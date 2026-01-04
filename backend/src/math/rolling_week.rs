use crate::math::math_utils::SegmentTree;
use crate::math::types::TotalData;
use serde::Serialize;

/// Struct to hold current min/max ranges from segment trees
pub struct CurrentRanges {
    pub tape_speed_min: u64,
    pub tape_speed_max: u64,
    pub oi_min: f64,
    pub oi_max: f64,
    pub perp_imbalance_max: f64,
    pub premium_min: f64,
    pub premium_max: f64,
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
/// - `relative_premium`: 0-100 scale, (value - min) / (max - min) * 100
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
    premium_tree: SegmentTree<f64>,
}

impl RollingWeeklyData {
    pub fn new() -> Self {
        let capacity = 10080;
        Self {
            data: vec![None; capacity],
            start_index: 0,
            len: 0,
            perp_imbalance_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            tape_speed_tree: SegmentTree::new(capacity, u64::MAX, 0),
            open_interest_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
            premium_tree: SegmentTree::new(capacity, f64::INFINITY, -f64::INFINITY),
        }
    }

    fn recalc_perp_relative(&mut self) {
        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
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
        let (pmin, _) = self.premium_tree.query_min();
        let (pmax, _) = self.premium_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            let raw = item_opt.premium.premium;
            item_opt.premium.relative_premium = if pmax > pmin {
                (raw - pmin) / (pmax - pmin) * 100.0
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

        // Check if we're about to overwrite an extreme value
        let old_was_extreme = if self.len == capacity {
            // Only check if buffer is full (we're actually overwriting)
            let (_, perp_max_idx_old) = self.perp_imbalance_tree.query_max();
            let (_, tape_max_idx_old) = self.tape_speed_tree.query_max();
            let (_, tape_min_idx_old) = self.tape_speed_tree.query_min();
            let (_, oi_max_idx_old) = self.open_interest_tree.query_max();
            let (_, oi_min_idx_old) = self.open_interest_tree.query_min();
            let (_, premium_max_idx_old) = self.premium_tree.query_max();
            let (_, premium_min_idx_old) = self.premium_tree.query_min();

            index == perp_max_idx_old
                || index == tape_max_idx_old
                || index == tape_min_idx_old
                || index == oi_max_idx_old
                || index == oi_min_idx_old
                || index == premium_max_idx_old
                || index == premium_min_idx_old
        } else {
            false
        };

        if let Some(old_item) = &self.data[index] {
            item.cumulative_perp_volume_delta -= old_item.imbalance.perp_volume_delta;
            item.cumulative_spot_volume_delta -= old_item.imbalance.spot_volume_delta;
        }

        let perp_price = item.candle.close;
        let spot_price = item.candle.spot_close;
        item.premium.premium = if spot_price != 0.0 {
            perp_price / spot_price
        } else {
            0.0
        };

        // Retrieve indices for potential recompute
        let (_, perp_max_idx) = self.perp_imbalance_tree.query_max();
        let (_, tape_max_idx) = self.tape_speed_tree.query_max();
        let (_, tape_min_idx) = self.tape_speed_tree.query_min();
        let (_, oi_max_idx) = self.open_interest_tree.query_max();
        let (_, oi_min_idx) = self.open_interest_tree.query_min();
        let (_, premium_max_idx) = self.premium_tree.query_max();
        let (_, premium_min_idx) = self.premium_tree.query_min();

        // Compute relative values for this item
        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        item.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
            // Preserve sign, normalize to -1 to 1 range
            item.imbalance.perp_imbalance / global_perp_max
        } else {
            0.0
        };

        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        if oi_max > oi_min {
            // 0 when at min, 100 when at max
            item.imbalance.relative_open_interest =
                (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
        } else {
            item.imbalance.relative_open_interest = 50.0; // Default to middle if no range
        }

        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        if ts_max > ts_min {
            item.tape.relative_tape_speed = ((item.tape.number_of_trades.saturating_sub(ts_min))
                as f64)
                / ((ts_max - ts_min) as f64)
                * 100.0;
        } else {
            item.tape.relative_tape_speed = 0.0;
        }

        let (pmin, _) = self.premium_tree.query_min();
        let (pmax, _) = self.premium_tree.query_max();
        if pmax > pmin {
            item.premium.relative_premium = (item.premium.premium - pmin) / (pmax - pmin) * 100.0;
        } else {
            item.premium.relative_premium = 0.0;
        }

        self.data[index] = Some(item.clone());

        self.perp_imbalance_tree
            .update(index, item.imbalance.perp_imbalance.abs());
        self.tape_speed_tree
            .update(index, item.tape.number_of_trades);
        self.open_interest_tree
            .update(index, item.imbalance.open_interest);
        self.premium_tree.update(index, item.premium.premium);

        // If we overwrote an extreme value, we need to recalculate everything
        if old_was_extreme {
            self.recalc_perp_relative();
            self.recalc_tape_relative();
            self.recalc_open_interest_relative();
            self.recalc_premium_relative();
            recalculated = true;
        } else {
            // Otherwise, only recalculate if the new value becomes an extreme
            if index == perp_max_idx {
                self.recalc_perp_relative();
                recalculated = true;
            }
            if index == tape_max_idx || index == tape_min_idx {
                self.recalc_tape_relative();
                recalculated = true;
            }
            if index == oi_max_idx || index == oi_min_idx {
                self.recalc_open_interest_relative();
                recalculated = true;
            }
            if index == premium_max_idx || index == premium_min_idx {
                self.recalc_premium_relative();
                recalculated = true;
            }
        }

        if self.len < capacity {
            self.len += 1;
        } else {
            self.start_index = (self.start_index + 1) % capacity;
        }

        recalculated
    }

    fn update_last(&mut self, mut item: TotalData) {
        if self.len == 0 {
            return;
        }

        let idx = (self.start_index + self.len - 1) % self.data.len();

        // Calculate premium
        let perp_price = item.candle.close;
        let spot_price = item.candle.spot_close;
        item.premium.premium = if spot_price != 0.0 {
            perp_price / spot_price
        } else {
            0.0
        };

        // Update relative values
        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        item.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
            // Preserve sign, normalize to -1 to 1 range
            item.imbalance.perp_imbalance / global_perp_max
        } else {
            0.0
        };

        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        if oi_max > oi_min {
            // 0 when at min, 100 when at max
            item.imbalance.relative_open_interest =
                (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
        } else {
            item.imbalance.relative_open_interest = 50.0; // Default to middle if no range
        }

        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        if ts_max > ts_min {
            item.tape.relative_tape_speed = ((item.tape.number_of_trades.saturating_sub(ts_min))
                as f64)
                / ((ts_max - ts_min) as f64)
                * 100.0;
        } else {
            item.tape.relative_tape_speed = 0.0;
        }

        let (pmin, _) = self.premium_tree.query_min();
        let (pmax, _) = self.premium_tree.query_max();
        if pmax > pmin {
            item.premium.relative_premium = (item.premium.premium - pmin) / (pmax - pmin) * 100.0;
        } else {
            item.premium.relative_premium = 0.0;
        }

        // Update the data
        self.data[idx] = Some(item.clone());

        // Update segment trees
        self.perp_imbalance_tree
            .update(idx, item.imbalance.perp_imbalance.abs());
        self.tape_speed_tree.update(idx, item.tape.number_of_trades);
        self.open_interest_tree
            .update(idx, item.imbalance.open_interest);
        self.premium_tree.update(idx, item.premium.premium);
    }
    /// Get current min/max ranges from segment trees for frontend calculation
    pub fn get_current_ranges(&self) -> CurrentRanges {
        // Tape speed min is always 0 (no trades at candle open)
        let (ts_max, _) = self.tape_speed_tree.query_max();
        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        let (perp_max, _) = self.perp_imbalance_tree.query_max();
        let (premium_min, _) = self.premium_tree.query_min();
        let (premium_max, _) = self.premium_tree.query_max();

        CurrentRanges {
            tape_speed_min: 0, // Always 0 for tape speed
            tape_speed_max: ts_max,
            oi_min,
            oi_max,
            perp_imbalance_max: perp_max,
            premium_min,
            premium_max,
        }
    }

    /// Calculate relative values for a given TotalData without modifying the buffer
    pub fn calculate_relative_values(&self, mut item: TotalData) -> TotalData {
        // Calculate relative perp imbalance
        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        item.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
            item.imbalance.perp_imbalance / global_perp_max
        } else {
            0.0
        };

        // Calculate relative open interest
        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        if oi_max > oi_min {
            item.imbalance.relative_open_interest =
                (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
        } else {
            item.imbalance.relative_open_interest = 50.0;
        }

        // Calculate relative tape speed - consider current value in calculation
        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();

        // Include current value in min/max calculation for better real-time response
        let effective_min = ts_min.min(item.tape.number_of_trades);
        let effective_max = ts_max.max(item.tape.number_of_trades);

        if effective_max > effective_min {
            item.tape.relative_tape_speed =
                ((item.tape.number_of_trades.saturating_sub(effective_min)) as f64)
                    / ((effective_max - effective_min) as f64)
                    * 100.0;
        } else {
            // If all values are the same, show 50% instead of 0
            item.tape.relative_tape_speed = 50.0;
        }

        // Calculate relative premium
        let (pmin, _) = self.premium_tree.query_min();
        let (pmax, _) = self.premium_tree.query_max();

        // Include current value in min/max calculation
        let effective_pmin = pmin.min(item.premium.premium);
        let effective_pmax = pmax.max(item.premium.premium);

        if effective_pmax > effective_pmin {
            item.premium.relative_premium =
                (item.premium.premium - effective_pmin) / (effective_pmax - effective_pmin) * 100.0;
        } else {
            item.premium.relative_premium = 50.0;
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

    /// Get all unique candles from the buffer, deduplicated by candle_open_time.
    /// Used when sending historical data to newly connected frontend clients.
    pub fn get_deduplicated_candles(&self) -> Vec<TotalData> {
        use std::collections::BTreeMap;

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

    /// Clean up old data to free memory
    /// Removes the oldest 10% of data when called
    pub fn cleanup_old_data(&mut self) {
        if self.len == 0 {
            return;
        }

        // Remove oldest 10% of data
        let to_remove = std::cmp::max(1, self.len / 10);

        for _ in 0..to_remove {
            if self.len == 0 {
                break;
            }

            // Clear the oldest entry
            let idx = self.start_index;
            if self.data[idx].is_some() {
                // Update segment trees to remove this value
                self.perp_imbalance_tree.update(idx, 0.0);
                self.tape_speed_tree.update(idx, 0);
                self.open_interest_tree.update(idx, 0.0);
                self.premium_tree.update(idx, 0.0);
            }

            self.data[idx] = None;
            self.start_index = (self.start_index + 1) % self.data.len();
            self.len -= 1;
        }

        // Recalculate all relative values after cleanup
        self.recalc_perp_relative();
        self.recalc_tape_relative();
        self.recalc_open_interest_relative();
        self.recalc_premium_relative();

        tracing::info!("Cleaned up {} old entries from buffer", to_remove);
    }
}
