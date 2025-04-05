use once_cell::sync::Lazy;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;

//
// Data Structures
//

#[derive(Debug, Clone, Serialize)]
pub struct Candle {
    pub time: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviationBand {
    pub time: u64,
    pub vwap: f64,
    pub std: f64,
    pub outer_upper: f64,
    pub outer_lower: f64,
    pub inner_upper: f64,
    pub inner_lower: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TapeSpeed {
    pub time: u64,
    pub number_of_trades: u64,
    pub relative_tape_speed: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PerpImbalance {
    pub time: u64,
    pub perp_imbalance: f64,
    pub relative_perp_imbalance: f64,
    pub open_interest: f64,
    pub relative_open_interest: f64,
    pub perp_volume_delta: f64,
    pub spot_volume_delta: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TotalData {
    pub candle: Candle,
    pub bands: DeviationBand,
    pub tape: TapeSpeed,
    pub imbalance: PerpImbalance,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
}

//
// Segment Tree Implementation
//

#[derive(Debug, Copy, Clone)]
struct Node<T> {
    min_val: T,
    min_idx: usize,
    max_val: T,
    max_idx: usize,
}

impl<T> Node<T>
where
    T: Copy,
{
    fn new(val: T, idx: usize) -> Self {
        Self {
            min_val: val,
            min_idx: idx,
            max_val: val,
            max_idx: idx,
        }
    }
}

#[derive(Debug, Clone)]
struct SegmentTree<T> {
    size: usize,        // number of leaves (next power of 2)
    tree: Vec<Node<T>>, // complete binary tree stored in a vector
    min_default: T,
    max_default: T,
}

impl<T> SegmentTree<T>
where
    T: Copy + PartialOrd,
{
    fn new(n: usize, min_default: T, max_default: T) -> Self {
        let size = n.next_power_of_two();
        let tree = vec![
            Node {
                min_val: min_default,
                min_idx: 0,
                max_val: max_default,
                max_idx: 0,
            };
            2 * size
        ];
        Self {
            size,
            tree,
            min_default,
            max_default,
        }
    }

    fn update(&mut self, pos: usize, value: T) {
        let mut idx = self.size + pos;
        self.tree[idx] = Node::new(value, pos);
        idx /= 2;
        while idx >= 1 {
            self.tree[idx] = Self::combine(self.tree[2 * idx], self.tree[2 * idx + 1]);
            if idx == 1 {
                break;
            }
            idx /= 2;
        }
    }

    fn combine(left: Node<T>, right: Node<T>) -> Node<T> {
        let (min_val, min_idx) = if left.min_val <= right.min_val {
            (left.min_val, left.min_idx)
        } else {
            (right.min_val, right.min_idx)
        };
        let (max_val, max_idx) = if left.max_val >= right.max_val {
            (left.max_val, left.max_idx)
        } else {
            (right.max_val, right.max_idx)
        };
        Node {
            min_val,
            min_idx,
            max_val,
            max_idx,
        }
    }

    fn query_min(&self) -> (T, usize) {
        (self.tree[1].min_val, self.tree[1].min_idx)
    }

    fn query_max(&self) -> (T, usize) {
        (self.tree[1].max_val, self.tree[1].max_idx)
    }
}

//
// RollingWeeklyData with Separate Relative Recalculation Functions
//

#[derive(Debug, Clone, Serialize)]
pub struct RollingWeeklyData {
    pub data: Vec<Option<TotalData>>,
    pub start_index: usize,
    pub len: usize,
    // Mark segment trees to be skipped for serialization.
    #[serde(skip)]
    perp_imbalance_tree: SegmentTree<f64>, // tracks absolute perp imbalance
    #[serde(skip)]
    tape_speed_tree: SegmentTree<u64>, // tracks number_of_trades
    #[serde(skip)]
    open_interest_tree: SegmentTree<f64>, // tracks open_interest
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
        }
    }

    // Recalculate only the relative perp imbalance values.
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

    // Recalculate only the relative open interest values.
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

    // Recalculate only the relative tape speed values.
    fn recalc_tape_relative(&mut self) {
        let (ts_min, _) = self.tape_speed_tree.query_min();
        let (ts_max, _) = self.tape_speed_tree.query_max();
        for item_opt in self.data.iter_mut().filter_map(|opt| opt.as_mut()) {
            if ts_max > ts_min {
                item_opt.tape.relative_tape_speed =
                    ((item_opt.tape.number_of_trades - ts_min) as f64) / ((ts_max - ts_min) as f64)
                        * 100.0;
            } else {
                item_opt.tape.relative_tape_speed = 0.0;
            }
        }
    }

    pub fn push(&mut self, mut item: TotalData) {
        let capacity = self.data.len();
        let index = (self.start_index + self.len) % capacity;

        // If overwriting an existing value, subtract its volume deltas.
        if let Some(old_item) = &self.data[index] {
            item.cumulative_perp_volume_delta -= old_item.imbalance.perp_volume_delta;
            item.cumulative_spot_volume_delta -= old_item.imbalance.spot_volume_delta;
        }

        // Record current extreme indexes before updating.
        let (_, perp_max_idx) = self.perp_imbalance_tree.query_max();
        let (_, tape_max_idx) = self.tape_speed_tree.query_max();
        let (_, tape_min_idx) = self.tape_speed_tree.query_min();
        let (_, oi_max_idx) = self.open_interest_tree.query_max();
        let (_, oi_min_idx) = self.open_interest_tree.query_min();

        // (Optional) Set the relative values on the new item based on current extremes.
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
            item.tape.relative_tape_speed =
                ((item.tape.number_of_trades - ts_min) as f64) / ((ts_max - ts_min) as f64) * 100.0;
        } else {
            item.tape.relative_tape_speed = 0.0;
        }

        // Insert the new TotalData into the buffer.
        self.data[index] = Some(item.clone());

        // Update the segment trees with the new values.
        self.perp_imbalance_tree
            .update(index, item.imbalance.perp_imbalance.abs());
        self.tape_speed_tree
            .update(index, item.tape.number_of_trades);
        self.open_interest_tree
            .update(index, item.imbalance.open_interest);

        // For each metric, if the overwritten index was one of the extremes, update only that metric.
        if index == perp_max_idx {
            self.recalc_perp_relative();
        }
        if index == tape_max_idx || index == tape_min_idx {
            self.recalc_tape_relative();
        }
        if index == oi_max_idx || index == oi_min_idx {
            self.recalc_open_interest_relative();
        }

        // Update circular buffer bookkeeping.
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
}

//
// CandlestickBuilder and TradeType
//

#[derive(Debug)]
pub struct CandlestickBuilder {
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    previous_candles: Vec<Candle>,
    current_trade_count: u64,
    current_perp_volume_delta: f64,
    current_spot_volume_delta: f64,
    cumulative_perp_volume_delta: f64,
    cumulative_spot_volume_delta: f64,
    interval: Duration,
}

#[derive(Debug)]
pub enum TradeType {
    Perp,
    Spot,
}

impl CandlestickBuilder {
    pub fn new(interval_secs: u64) -> Self {
        Self {
            current_candle: None,
            current_interval_time: None,
            previous_candles: Vec::new(),
            current_trade_count: 0,
            current_perp_volume_delta: 0.0,
            current_spot_volume_delta: 0.0,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            interval: Duration::from_secs(interval_secs),
        }
    }

    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
    ) -> Option<TotalData> {
        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        match self.current_interval_time {
            Some(current_time) if current_time == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    candle.high = candle.high.max(price);
                    candle.low = candle.low.min(price);
                    candle.close = price;
                    match trade_type {
                        TradeType::Perp => {
                            candle.volume += price * quantity;
                            let delta = if is_buy {
                                price * quantity
                            } else {
                                -price * quantity
                            };
                            self.current_perp_volume_delta += delta;
                            self.cumulative_perp_volume_delta += delta;
                            self.current_trade_count += 1;
                        }
                        TradeType::Spot => {
                            let delta = if is_buy {
                                price * quantity
                            } else {
                                -price * quantity
                            };
                            self.current_spot_volume_delta += delta;
                            self.cumulative_spot_volume_delta += delta;
                        }
                    }
                }
                None
            }
            Some(_) => {
                let finalized = self.current_candle.take().unwrap();
                self.previous_candles.push(finalized.clone());
                let bands = calculate_deviation_band(&self.previous_candles, 2.5);
                let tape = TapeSpeed {
                    time: finalized.time,
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                };
                let perp_imbalance_value =
                    self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta;
                let imbalance = PerpImbalance {
                    time: finalized.time,
                    perp_imbalance: perp_imbalance_value,
                    relative_perp_imbalance: 0.0,
                    open_interest: 0.0,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                };

                self.current_interval_time = Some(interval_start);
                self.current_trade_count = if let TradeType::Perp = trade_type {
                    1
                } else {
                    0
                };
                self.current_perp_volume_delta = if let TradeType::Perp = trade_type {
                    if is_buy {
                        price * quantity
                    } else {
                        price * -quantity
                    }
                } else {
                    0.0
                };
                self.current_spot_volume_delta = if let TradeType::Spot = trade_type {
                    if is_buy {
                        price * quantity
                    } else {
                        -price * -quantity
                    }
                } else {
                    0.0
                };

                self.current_candle = Some(Candle {
                    time: interval_start,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: if let TradeType::Perp = trade_type {
                        price * quantity
                    } else {
                        0.0
                    },
                });

                Some(TotalData {
                    candle: finalized,
                    bands,
                    tape,
                    imbalance,
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                })
            }
            None => {
                self.current_interval_time = Some(interval_start);
                self.current_trade_count = if let TradeType::Perp = trade_type {
                    1
                } else {
                    0
                };
                let perp_delta = if let TradeType::Perp = trade_type {
                    if is_buy {
                        price * quantity
                    } else {
                        -price * quantity
                    }
                } else {
                    0.0
                };
                let spot_delta = if let TradeType::Spot = trade_type {
                    if is_buy {
                        price * quantity
                    } else {
                        -price * quantity
                    }
                } else {
                    0.0
                };
                self.current_perp_volume_delta = perp_delta;
                self.current_spot_volume_delta = spot_delta;
                self.cumulative_perp_volume_delta += perp_delta;
                self.cumulative_spot_volume_delta += spot_delta;

                self.current_candle = Some(Candle {
                    time: interval_start,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: if let TradeType::Perp = trade_type {
                        price * quantity
                    } else {
                        0.0
                    },
                });
                None
            }
        }
    }

    pub fn flush(&mut self) -> Option<TotalData> {
        self.current_interval_time.take().and_then(|_time| {
            self.current_candle.take().map(|candle| {
                self.previous_candles.push(candle.clone());
                let bands = calculate_deviation_band(&self.previous_candles, 2.5);
                let tape = TapeSpeed {
                    time: candle.time,
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                };
                let perp_imbalance_value =
                    self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta;
                let imbalance = PerpImbalance {
                    time: candle.time,
                    perp_imbalance: perp_imbalance_value,
                    relative_perp_imbalance: 0.0,
                    open_interest: 0.0,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                };
                TotalData {
                    candle,
                    bands,
                    tape,
                    imbalance,
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                }
            })
        })
    }
}

static CANDLE_BUILDER: Lazy<Mutex<CandlestickBuilder>> =
    Lazy::new(|| Mutex::new(CandlestickBuilder::new(60)));

pub fn process_trade(
    price: f64,
    quantity: f64,
    is_buy: bool,
    trade_time_ms: u64,
    trade_type: TradeType,
) {
    let mut builder = CANDLE_BUILDER.lock().unwrap();
    if let Some(total_data) =
        builder.process_trade(price, quantity, is_buy, trade_time_ms, trade_type)
    {
        println!(
            "Finalized TotalData: time={}, data={:?}",
            total_data.candle.time, total_data
        );
        // TODO: handle finalized data (store, broadcast, etc.)
    }
}

/// Calculate deviation band based on a list of candles.
fn calculate_deviation_band(candles: &[Candle], multiplier: f64) -> DeviationBand {
    let mut sum_weights = 0.0;
    let mut weighted_mean = 0.0;
    let mut s = 0.0;

    for candle in candles {
        let typical_price = (candle.high + candle.low + candle.close) / 3.0;
        let weight = candle.volume;

        let new_sum_weights = sum_weights + weight;
        let delta = typical_price - weighted_mean;
        weighted_mean += (weight / new_sum_weights) * delta;
        s += weight * (typical_price - weighted_mean) * delta;
        sum_weights = new_sum_weights;
    }

    let std = (s / sum_weights).sqrt();
    let vwap = weighted_mean;
    let outer_upper = vwap + multiplier * std;
    let outer_lower = vwap - multiplier * std;
    let inner_upper = (vwap + outer_upper) / 2.0;
    let inner_lower = (vwap + outer_lower) / 2.0;
    let latest_time = candles.last().map_or(0, |c| c.time);

    DeviationBand {
        time: latest_time,
        vwap,
        std,
        outer_upper,
        outer_lower,
        inner_upper,
        inner_lower,
    }
}
