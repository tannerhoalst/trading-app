// src/math/rolling_week.rs

use crate::math::math_utils::SegmentTree;
use crate::math::pixel_mapper::PixelMappers;
use crate::math::types::TotalData;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct RollingWeeklyData {
    pub data: Vec<Option<TotalData>>,
    pub start_index: usize,
    pub len: usize,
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
                item_opt.imbalance.relative_open_interest =
                    (item_opt.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
            } else {
                item_opt.imbalance.relative_open_interest = 0.0;
            }
        }
    }

    fn recalc_tape_relative(&mut self) {
        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            if ts_max > ts_min {
                // Use saturating_sub to avoid underflow
                item_opt.tape.relative_tape_speed =
                    ((item_opt.tape.number_of_trades.saturating_sub(ts_min)) as f64)
                        / ((ts_max - ts_min) as f64)
                        * 100.0;
            } else {
                item_opt.tape.relative_tape_speed = 0.0;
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

    pub fn push(&mut self, mut item: TotalData) {
        let capacity = self.data.len();
        let index = (self.start_index + self.len) % capacity;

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

        let (_, perp_max_idx) = self.perp_imbalance_tree.query_max();
        let (_, tape_max_idx) = self.tape_speed_tree.query_max();
        let (_, tape_min_idx) = self.tape_speed_tree.query_min();
        let (_, oi_max_idx) = self.open_interest_tree.query_max();
        let (_, oi_min_idx) = self.open_interest_tree.query_min();
        let (_, premium_max_idx) = self.premium_tree.query_max();
        let (_, premium_min_idx) = self.premium_tree.query_min();

        let (global_perp_max, _) = self.perp_imbalance_tree.query_max();
        item.imbalance.relative_perp_imbalance = if global_perp_max != 0.0 {
            item.imbalance.perp_imbalance / global_perp_max
        } else {
            0.0
        };

        let (oi_min, _) = self.open_interest_tree.query_min();
        let (oi_max, _) = self.open_interest_tree.query_max();
        if oi_max > oi_min {
            item.imbalance.relative_open_interest =
                (item.imbalance.open_interest - oi_min) / (oi_max - oi_min) * 100.0;
        } else {
            item.imbalance.relative_open_interest = 0.0;
        }

        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        if ts_max > ts_min {
            // Use saturating_sub here as well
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

        if index == perp_max_idx {
            self.recalc_perp_relative();
        }
        if index == tape_max_idx || index == tape_min_idx {
            self.recalc_tape_relative();
        }
        if index == oi_max_idx || index == oi_min_idx {
            self.recalc_open_interest_relative();
        }
        if index == premium_max_idx || index == premium_min_idx {
            self.recalc_premium_relative();
        }

        if self.len < capacity {
            self.len += 1;
        } else {
            self.start_index = (self.start_index + 1) % capacity;
        }
    }

    pub fn get_all(&self) -> Vec<&TotalData> {
        (0..self.len)
            .map(|i| &self.data[(self.start_index + i) % self.data.len()])
            .filter_map(|d| d.as_ref())
            .collect()
    }

    pub fn get_latest(&self) -> Option<TotalData> {
        if self.len == 0 {
            None
        } else {
            let idx = (self.start_index + self.len - 1) % self.data.len();
            // Clone the item (assuming TotalData: Clone)
            self.data[idx].clone()
        }
    }

    /// Constructs pixel mappers for each panel (price, open interest, tape speed, premium)
    /// using the min/max values stored/calculated from the data and segment trees.
    /// Constructs pixel mappers for each panel (price, open interest, tape speed, premium)
    /// using the min/max values stored/calculated from the data and segment trees.
    pub fn get_pixel_mappers(&self) -> PixelMappers {
        use crate::math::pixel_mapper::{
            INDICATOR_PANEL_HEIGHT, PRICE_PANEL_HEIGHT, PixelMapper, PixelMappers,
        };

        // === PRICE RANGE === (unchanged) …
        let (mut price_min, mut price_max) = self
            .data
            .iter()
            .filter_map(|d| d.as_ref())
            .map(|d| (d.candle.low, d.candle.high))
            .fold(
                (f64::INFINITY, -f64::INFINITY),
                |(min_acc, max_acc), (low, high)| (min_acc.min(low), max_acc.max(high)),
            );
        if price_min == f64::INFINITY
            || price_max == -f64::INFINITY
            || (price_max - price_min).abs() < std::f64::EPSILON
        {
            if let Some(first) = self.data.iter().filter_map(|d| d.as_ref()).next() {
                let base_price = first.candle.close;
                price_min = base_price * 0.985;
                price_max = base_price * 1.015;
            } else {
                price_min = 0.0;
                price_max = 1.0;
            }
        }

        // === TAPE SPEED ===
        // Always map the backend‐computed relative_tape_speed (0…100) to the panel
        let ts_min = 0.0;
        let ts_max = 100.0;

        // === OPEN INTEREST === (unchanged) …
        let (mut oi_min, _) = self.open_interest_tree.query_min();
        let (mut oi_max, _) = self.open_interest_tree.query_max();
        if oi_max - oi_min < std::f64::EPSILON {
            oi_min = 0.0;
            oi_max = 100_000.0;
        }

        // === PREMIUM === (unchanged) …
        let (mut premium_min, _) = self.premium_tree.query_min();
        let (mut premium_max, _) = self.premium_tree.query_max();
        if premium_max - premium_min < std::f64::EPSILON {
            premium_min = 0.99;
            premium_max = 1.01;
        }

        PixelMappers {
            price: Some(PixelMapper::new(price_min, price_max, PRICE_PANEL_HEIGHT)),
            tape_speed: Some(PixelMapper::new(ts_min, ts_max, INDICATOR_PANEL_HEIGHT)),
            open_interest: Some(PixelMapper::new(oi_min, oi_max, INDICATOR_PANEL_HEIGHT)),
            premium: Some(PixelMapper::new(
                premium_min,
                premium_max,
                INDICATOR_PANEL_HEIGHT,
            )),
        }
    }
}
