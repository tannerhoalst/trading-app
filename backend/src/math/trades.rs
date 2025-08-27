use crate::math::types::{
    Candle, DeviationBand, PerpImbalance, PremiumIndex, TapeSpeed, TotalData,
};
use std::collections::VecDeque;
use std::time::Duration;

/// Helper function to get the current Unix timestamp (in milli-seconds)
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug, Clone)]
pub struct OpenInterestUpdate {
    pub value: f64,
    pub timestamp: u64,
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
    latest_open_interest: f64,  // Current open interest value
    open_interest_history: VecDeque<OpenInterestUpdate>,  // History for tracking changes
    open_interest_at_candle_start: f64,  // OI at start of current candle
    last_open_interest_update_time: u64,  // Timestamp of last OI update
    interval: Duration,
    last_computed_bands: DeviationBand,  // Cache the last computed bands
}

#[derive(Debug)]
pub enum TradeType {
    Perp,
    Spot,
}

impl CandlestickBuilder {
    pub fn get_latest_open_interest(&self) -> f64 {
        self.latest_open_interest
    }
    
    pub fn update_open_interest(&mut self, open_interest: f64) {
        let now = current_unix_time();
        
        // Log significant changes (> 0.01% change)
        let change_pct = if self.latest_open_interest != 0.0 {
            ((open_interest - self.latest_open_interest) / self.latest_open_interest * 100.0).abs()
        } else {
            100.0
        };
        
        if change_pct > 0.01 {
            println!(
                "[OI UPDATE] {} -> {} BTC ({:.3}% change) at {}",
                self.latest_open_interest, open_interest, change_pct, now
            );
        }
        
        // Update tracking
        self.latest_open_interest = open_interest;
        self.last_open_interest_update_time = now;
        
        // Store in history (keep last 100 updates for analysis)
        self.open_interest_history.push_back(OpenInterestUpdate {
            value: open_interest,
            timestamp: now,
        });
        
        // Maintain reasonable history size
        while self.open_interest_history.len() > 100 {
            self.open_interest_history.pop_front();
        }
    }
    
    pub fn get_open_interest_for_timestamp(&self, timestamp: u64) -> f64 {
        // Find the most recent OI update before or at the given timestamp
        for update in self.open_interest_history.iter().rev() {
            if update.timestamp <= timestamp {
                return update.value;
            }
        }
        // If no historical data, return current value
        self.latest_open_interest
    }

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
            latest_open_interest: 0.0,
            open_interest_history: VecDeque::new(),
            open_interest_at_candle_start: 0.0,
            last_open_interest_update_time: 0,
            interval: Duration::from_secs(interval_secs),
            last_computed_bands: DeviationBand {
                vwap: 0.0,
                std: 0.0,
                outer_upper: 0.0,
                outer_lower: 0.0,
                inner_upper: 0.0,
                inner_lower: 0.0,
            },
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

                // Compute deviation bands including the just-finalized candle (only on candle completion)
                self.last_computed_bands = 
                    super::deviation::calculate_deviation_band(&self.previous_candles, 2.5);
                let bands = self.last_computed_bands.clone();
                let tape = TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0,
                };
                let perp_imbalance_value =
                    self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta;
                let imbalance = PerpImbalance {
                    perp_imbalance: perp_imbalance_value,
                    relative_perp_imbalance: 0.0,
                    open_interest: self.latest_open_interest,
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
                // Capture open interest at the start of the first candle
                self.open_interest_at_candle_start = self.latest_open_interest;
                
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

    /// live_total_data provides a real-time snapshot without finalizing the current candle.
    pub fn live_total_data(&self) -> Option<TotalData> {
        self.current_candle.as_ref().map(|candle| {
            // Clone and sanitize the candle low bound
            let mut sanitized_candle = candle.clone();
            if sanitized_candle.low <= 0.0 {
                sanitized_candle.low = sanitized_candle.open;
            }
            let now = current_unix_time();
            
            // Use the last computed bands (computed when previous candle completed)
            // This avoids recalculating on every update
            let bands = self.last_computed_bands.clone();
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
                    open_interest: self.latest_open_interest,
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
