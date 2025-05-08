use crate::math::types::{
    Candle, DeviationBand, PerpImbalance, PremiumIndex, TapeSpeed, TotalData,
};
use std::time::Duration;

/// Helper function to get the current Unix timestamp (in milli-seconds)
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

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
    latest_spot_price: f64,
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
            latest_spot_price: 0.0,
            interval: Duration::from_secs(interval_secs),
        }
    }

    /// process_trade updates the in-progress candle with new trade data.
    /// When a trade falls into a new interval, it finalizes the previous candle and returns a TotalData snapshot.
    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
    ) -> Option<TotalData> {
        // Guard against invalid prices
        if price <= 0.0 {
            return None;
        }

        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        match self.current_interval_time {
            // Same interval: update existing candle
            Some(current_time) if current_time == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    candle.high = candle.high.max(price);
                    candle.low = candle.low.min(price);
                    candle.close = price;
                    if let TradeType::Spot = trade_type {
                        self.latest_spot_price = price;
                    }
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
            // New interval: finalize old candle, start new
            Some(_) => {
                let candle_open_time = self.current_interval_time.unwrap();
                let mut finalized = self.current_candle.take().unwrap();
                // Clamp any zero or negative lows
                if finalized.low <= 0.0 {
                    finalized.low = finalized.open;
                }
                self.previous_candles.push(finalized.clone());
                let now = current_unix_time();

                // Compute deviation bands
                let bands: DeviationBand =
                    super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
                let tape = TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                };
                let perp_imbalance_value =
                    self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta;
                let imbalance = PerpImbalance {
                    perp_imbalance: perp_imbalance_value,
                    relative_perp_imbalance: 0.0,
                    open_interest: 0.0,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                };
                let premium = PremiumIndex {
                    premium: if self.latest_spot_price != 0.0 {
                        finalized.close / self.latest_spot_price
                    } else {
                        0.0
                    },
                    relative_premium: 0.0,
                };

                // Start new candle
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
                        -price * quantity
                    }
                } else {
                    0.0
                };
                self.current_spot_volume_delta = if let TradeType::Spot = trade_type {
                    if is_buy {
                        price * quantity
                    } else {
                        -price * quantity
                    }
                } else {
                    0.0
                };
                if let TradeType::Spot = trade_type {
                    self.latest_spot_price = price;
                }
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    spot_close: self.latest_spot_price,
                    volume: if let TradeType::Perp = trade_type {
                        price * quantity
                    } else {
                        0.0
                    },
                });

                Some(TotalData {
                    candle_open_time,
                    current_time: now,
                    candle: finalized,
                    bands,
                    tape,
                    imbalance,
                    premium,
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                })
            }
            // First trade ever: initialize candle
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
                if let TradeType::Spot = trade_type {
                    self.latest_spot_price = price;
                }
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    spot_close: self.latest_spot_price,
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

    /// flush finalizes the current candle and returns a TotalData snapshot.
    pub fn flush(&mut self) -> Option<TotalData> {
        self.current_interval_time.take().and_then(|open_time| {
            self.current_candle.take().map(|mut candle| {
                if candle.low <= 0.0 {
                    candle.low = candle.open;
                }
                self.previous_candles.push(candle.clone());
                let now = current_unix_time();
                let bands = super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
                let tape = TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                };
                let perp_imbalance_value =
                    self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta;
                let imbalance = PerpImbalance {
                    perp_imbalance: perp_imbalance_value,
                    relative_perp_imbalance: 0.0,
                    open_interest: 0.0,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                };
                let premium = PremiumIndex {
                    premium: if self.latest_spot_price != 0.0 {
                        candle.close / self.latest_spot_price
                    } else {
                        0.0
                    },
                    relative_premium: 0.0,
                };
                TotalData {
                    candle_open_time: open_time,
                    current_time: now,
                    candle,
                    bands,
                    tape,
                    imbalance,
                    premium,
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                }
            })
        })
    }

    /// live_total_data returns a live snapshot of the current candle.
    pub fn live_total_data(&self) -> Option<TotalData> {
        self.current_candle.as_ref().map(|candle| {
            // Clone and sanitize the candle low bound
            let mut sanitized_candle = candle.clone();
            if sanitized_candle.low <= 0.0 {
                sanitized_candle.low = sanitized_candle.open;
            }
            let now = current_unix_time();
            // Compute deviation bands based on history
            let bands = super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
            // Compute premium from sanitized close
            let premium_val = if self.latest_spot_price != 0.0 {
                sanitized_candle.close / self.latest_spot_price
            } else {
                0.0
            };
            TotalData {
                candle_open_time: self.current_interval_time.unwrap_or(now),
                current_time: now,
                bands,
                tape: TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                },
                imbalance: PerpImbalance {
                    perp_imbalance: self.cumulative_perp_volume_delta
                        - self.cumulative_spot_volume_delta,
                    relative_perp_imbalance: 0.0,
                    open_interest: 0.0,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                },
                premium: PremiumIndex {
                    premium: premium_val,
                    relative_premium: 0.0,
                },
                cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                // Move sanitized_candle here
                candle: sanitized_candle,
            }
        })
    }
}
