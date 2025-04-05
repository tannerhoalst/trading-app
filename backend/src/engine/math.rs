use once_cell::sync::Lazy;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Candle {
    pub time: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub volume_delta: f64,
    pub number_of_trades: u64,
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
pub struct TotalData {
    pub candle: Candle,
    pub bands: DeviationBand,
}

#[derive(Debug)]
pub struct CandlestickBuilder {
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    previous_candles: Vec<Candle>,
    interval: Duration,
}

impl CandlestickBuilder {
    pub fn new(interval_secs: u64) -> Self {
        Self {
            current_candle: None,
            current_interval_time: None,
            previous_candles: Vec::new(),
            interval: Duration::from_secs(interval_secs),
        }
    }

    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
    ) -> Option<TotalData> {
        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        match self.current_interval_time {
            Some(current_time) if current_time == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    candle.high = candle.high.max(price);
                    candle.low = candle.low.min(price);
                    candle.close = price;
                    candle.volume += price * quantity;
                    candle.volume_delta += if is_buy {
                        price * quantity
                    } else {
                        price * -quantity
                    };
                    candle.number_of_trades += 1;
                }
                None
            }
            Some(_) => {
                let finalized = self.current_candle.take().unwrap();
                self.previous_candles.push(finalized.clone());
                let bands = calculate_deviation_band(&self.previous_candles, 2.5);

                self.current_interval_time = Some(interval_start);
                self.current_candle = Some(Candle {
                    time: interval_start,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: price * quantity,
                    volume_delta: if is_buy {
                        price * quantity
                    } else {
                        -price * quantity
                    },
                    number_of_trades: 1,
                });

                Some(TotalData {
                    candle: finalized,
                    bands,
                })
            }
            None => {
                self.current_interval_time = Some(interval_start);
                self.current_candle = Some(Candle {
                    time: interval_start,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: price * quantity,
                    volume_delta: if is_buy {
                        price * quantity
                    } else {
                        -price * quantity
                    },
                    number_of_trades: 1,
                });
                None
            }
        }
    }

    pub fn flush(&mut self) -> Option<TotalData> {
        self.current_interval_time.take().and_then(|time| {
            self.current_candle.take().map(|mut candle| {
                candle.time = time;
                self.previous_candles.push(candle.clone());
                let bands = calculate_deviation_band(&self.previous_candles, 2.5);
                TotalData { candle, bands }
            })
        })
    }
}

static CANDLE_BUILDER: Lazy<Mutex<CandlestickBuilder>> =
    Lazy::new(|| Mutex::new(CandlestickBuilder::new(60)));

pub fn process_trade(price: f64, quantity: f64, is_buy: bool, trade_time_ms: u64) {
    let mut builder = CANDLE_BUILDER.lock().unwrap();
    if let Some(total_data) = builder.process_trade(price, quantity, is_buy, trade_time_ms) {
        println!(
            "Finalized TotalData: time={}, data={:?}",
            total_data.candle.time, total_data
        );
        // TODO: handle finalized data (store, broadcast, etc.)
    }
}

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
