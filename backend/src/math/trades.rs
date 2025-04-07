// src/math/trades.rs
use crate::math::types::{Candle, PerpImbalance, PremiumIndex, TapeSpeed, TotalData};
use std::time::Duration;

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
            Some(_) => {
                let finalized = self.current_candle.take().unwrap();
                self.previous_candles.push(finalized.clone());
                let bands = super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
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
                let premium = PremiumIndex {
                    time: finalized.time,
                    premium: if self.latest_spot_price != 0.0 {
                        finalized.close / self.latest_spot_price
                    } else {
                        0.0
                    },
                    relative_premium: 0.0,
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
                    time: interval_start,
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
                    candle: finalized,
                    bands,
                    tape,
                    imbalance,
                    premium,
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

                if let TradeType::Spot = trade_type {
                    self.latest_spot_price = price;
                }

                self.current_candle = Some(Candle {
                    time: interval_start,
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

    pub fn flush(&mut self) -> Option<TotalData> {
        self.current_interval_time.take().and_then(|_time| {
            self.current_candle.take().map(|candle| {
                self.previous_candles.push(candle.clone());
                let bands = super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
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
                let premium = PremiumIndex {
                    time: candle.time,
                    premium: if self.latest_spot_price != 0.0 {
                        candle.close / self.latest_spot_price
                    } else {
                        0.0
                    },
                    relative_premium: 0.0,
                };
                TotalData {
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
}
