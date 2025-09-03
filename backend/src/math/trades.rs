use crate::math::spot_pressure::SpotPressureCalculator;
use crate::math::stochastic::{StochasticEngine, EngineConfig};
use crate::math::tpo::TpoProfileManager;
use crate::math::volume_profile::VolumeProfileManager;
use crate::math::types::{
    BookBalance, Candle, DeviationBand, LiquidationDelta, PerpImbalance, PremiumIndex, TapeSpeed,
    TotalData, TpoSummary, VolumeProfileSummary,
};
use std::sync::Arc;
use std::time::Duration;

/// Helper function to get the current Unix timestamp (in milli-seconds)
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Check if it's time to reset VWAP (Monday 13:30 UTC)
fn should_reset_vwap(current_time_ms: u64, last_reset: u64) -> bool {
    use chrono::{DateTime, Datelike, Timelike, Utc, Weekday};
    
    let current_secs = (current_time_ms / 1000) as i64;
    let last_reset_secs = (last_reset / 1000) as i64;
    
    // Convert to DateTime<Utc>
    let current_dt = DateTime::from_timestamp(current_secs, 0)
        .unwrap_or_else(|| Utc::now())
        .naive_utc();
    let last_reset_dt = DateTime::from_timestamp(last_reset_secs, 0)
        .unwrap_or_else(|| Utc::now())
        .naive_utc();
    
    // Check if we've crossed Monday 13:30 UTC
    let is_past_reset_time = current_dt.weekday() == Weekday::Mon 
        && current_dt.hour() >= 13 
        && current_dt.minute() >= 30;
    
    let was_before_reset = last_reset_dt.weekday() != Weekday::Mon 
        || last_reset_dt.hour() < 13 
        || (last_reset_dt.hour() == 13 && last_reset_dt.minute() < 30);
    
    // Also check if more than 7 days have passed
    let week_passed = (current_secs - last_reset_secs) > (7 * 24 * 60 * 60);
    
    (is_past_reset_time && was_before_reset) || week_passed
}

/// Enhanced candlestick builder with all indicators from PDF
#[derive(Debug)]
pub struct EnhancedCandlestickBuilder {
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    previous_candles: Vec<Candle>,
    vwap_candles: Vec<Candle>, // Separate vector for VWAP that resets weekly
    last_vwap_reset: u64,       // Timestamp of last VWAP reset

    // Trade counts and volume deltas
    current_trade_count: u64,
    current_perp_volume_delta: f64,
    current_spot_volume_delta: f64,
    cumulative_perp_volume_delta: f64,
    cumulative_spot_volume_delta: f64,

    // Price tracking
    latest_spot_price: f64,
    latest_perp_price: f64,  // Track latest perp price separately
    latest_bid: f64,
    latest_ask: f64,

    // Open interest tracking
    latest_open_interest: f64,
    open_interest_at_candle_start: f64,
    last_open_interest_update_time: u64,

    // Liquidations tracking
    cumulative_buy_liquidations: f64,
    cumulative_sell_liquidations: f64,
    current_candle_liquidations: f64,

    // Spot pressure calculator
    spot_pressure_calc: Arc<SpotPressureCalculator>,

    // Book balance tracking
    current_book_balance: BookBalance,

    // TPO and Volume Profile managers
    tpo_manager: Arc<TpoProfileManager>,
    volume_manager: Arc<VolumeProfileManager>,
    
    // Stochastic engine
    stochastic_engine: Arc<StochasticEngine>,

    // Configuration
    interval: Duration,
    last_computed_bands: DeviationBand,
    
    // Profile change tracking
    profile_change_pending: bool,
}

#[derive(Debug)]
pub enum TradeType {
    Perp,
    Spot,
}

impl EnhancedCandlestickBuilder {
    pub fn new(interval_secs: u64) -> Self {
        // Use 10 cent tick size for BTC/USDT
        let tick_size = 0.1;
        
        // Configure stochastic engine for real-time trading
        let stochastic_config = EngineConfig {
            paths_per_simulation: 5000,  // Balance between speed and accuracy
            time_steps: 60,  // 60 steps for hourly projections
            max_horizon_hours: 24.0,
            cache_ttl_millis: 500,  // 0.5 second cache for real-time updates
            use_antithetic: true,
        };
        
        Self {
            current_candle: None,
            current_interval_time: None,
            previous_candles: Vec::with_capacity(1440), // 24 hours of 1-min candles
            vwap_candles: Vec::with_capacity(10080), // 7 days of 1-min candles
            last_vwap_reset: 0,
            current_trade_count: 0,
            current_perp_volume_delta: 0.0,
            current_spot_volume_delta: 0.0,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            latest_spot_price: 100000.0,  // Initialize with a reasonable default BTC price
            latest_perp_price: 100000.0,  // Initialize with a reasonable default BTC price
            latest_bid: 0.0,
            latest_ask: 0.0,
            latest_open_interest: 0.0,
            open_interest_at_candle_start: 0.0,
            last_open_interest_update_time: 0,
            cumulative_buy_liquidations: 0.0,
            cumulative_sell_liquidations: 0.0,
            current_candle_liquidations: 0.0,
            spot_pressure_calc: Arc::new(SpotPressureCalculator::new()),
            current_book_balance: BookBalance::default(),
            tpo_manager: Arc::new(TpoProfileManager::new(tick_size)),
            volume_manager: Arc::new(VolumeProfileManager::new(tick_size)),
            stochastic_engine: Arc::new(StochasticEngine::new(stochastic_config)),
            interval: Duration::from_secs(interval_secs),
            last_computed_bands: DeviationBand {
                vwap: 0.0,
                std: 0.0,
                outer_upper: 0.0,
                outer_lower: 0.0,
                inner_upper: 0.0,
                inner_lower: 0.0,
            },
            profile_change_pending: false,
        }
    }

    /// Update order book metrics (bid/ask prices)
    pub fn update_order_book(&mut self, bid: f64, ask: f64) {
        self.latest_bid = bid;
        self.latest_ask = ask;
        self.spot_pressure_calc.update_mid_price(bid, ask);
    }

    /// Update book balance from order book depth
    #[allow(dead_code)]
    pub fn update_book_balance(&mut self, balance: BookBalance) {
        self.current_book_balance = balance;
    }

    /// Process a liquidation event
    #[allow(dead_code)]
    pub fn process_liquidation(&mut self, amount: f64, is_buy_liquidation: bool) {
        let signed_amount = if is_buy_liquidation { amount } else { -amount };

        if is_buy_liquidation {
            self.cumulative_buy_liquidations += amount;
        } else {
            self.cumulative_sell_liquidations += amount;
        }

        self.current_candle_liquidations += signed_amount;
    }

    /// Update open interest
    pub fn update_open_interest(&mut self, open_interest: f64) {
        let now = current_unix_time();

        // Log significant changes (> 0.01% change)
        let change_pct = if self.latest_open_interest != 0.0 {
            ((open_interest - self.latest_open_interest) / self.latest_open_interest * 100.0).abs()
        } else {
            100.0
        };

        if change_pct > 0.01 {
            tracing::debug!(
                "[OI UPDATE] {} -> {} BTC ({:.3}% change) at {}",
                self.latest_open_interest,
                open_interest,
                change_pct,
                now
            );
        }

        self.latest_open_interest = open_interest;
        self.last_open_interest_update_time = now;
    }

    /// Get latest open interest
    pub fn get_latest_open_interest(&self) -> f64 {
        self.latest_open_interest
    }

    /// Get the current in-progress candle as TotalData (for real-time updates)
    pub fn get_current_candle_data(&self) -> Option<TotalData> {
        if let (Some(candle), Some(interval_time)) =
            (&self.current_candle, self.current_interval_time)
        {
            Some(TotalData {
                candle_open_time: interval_time,
                current_time: current_unix_time(),
                candle: candle.clone(),
                bands: self.last_computed_bands.clone(),
                tape: TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0, // Will be calculated by buffer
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
                    premium: if self.latest_spot_price != 0.0 {
                        candle.close / self.latest_spot_price
                    } else {
                        0.0  // Use 0.0 to indicate no valid premium data yet
                    },
                    relative_premium: 0.0,
                },
                spot_pressure: self.spot_pressure_calc.current_pressure(),
                book_balance: self.current_book_balance.clone(),
                liquidations: LiquidationDelta {
                    cumulative_delta: self.cumulative_buy_liquidations
                        - self.cumulative_sell_liquidations,
                    buy_liquidations: self.cumulative_buy_liquidations,
                    sell_liquidations: self.cumulative_sell_liquidations.abs(),
                    relative_delta: 0.0,
                },
                cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                tpo: self.get_tpo_summary(),
                volume_profile: self.get_volume_profile_summary(),
            })
        } else {
            None
        }
    }

    /// Get current TPO summary
    pub fn get_tpo_summary(&self) -> TpoSummary {
        let daily_profile = self.tpo_manager.daily_profile.read();
        TpoSummary {
            poc: daily_profile.poc_price,
            value_area_high: daily_profile.value_area_high,
            value_area_low: daily_profile.value_area_low,
            initial_balance_high: daily_profile.initial_balance_high,
            initial_balance_low: daily_profile.initial_balance_low,
            current_period: daily_profile.current_period.letter,
            total_tpos: daily_profile.total_tpos,
        }
    }
    
    /// Get current Volume Profile summary
    pub fn get_volume_profile_summary(&self) -> VolumeProfileSummary {
        let session_profile = self.volume_manager.session_profile.read();
        VolumeProfileSummary {
            poc: session_profile.poc_price,
            value_area_high: session_profile.value_area_high,
            value_area_low: session_profile.value_area_low,
            total_volume: session_profile.total_volume,
            delta: session_profile.total_buy_volume - session_profile.total_sell_volume,
            high_volume_nodes: session_profile.high_volume_nodes.clone(),
            low_volume_nodes: session_profile.low_volume_nodes.clone(),
        }
    }

    /// Process a trade and update indicators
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
            tracing::warn!("Invalid price {} received, skipping trade", price);
            return None;
        }
        
        // Update TPO and Volume Profile with trade data
        // Use perp price for market profile as it's the primary trading instrument
        let mut profile_changed = false;
        if let TradeType::Perp = trade_type {
            let volume = price * quantity;
            // Check if TPO POC changed significantly
            if self.tpo_manager.process_trade(price, volume, trade_time_ms) {
                profile_changed = true;
            }
            // Check if Volume Profile POC changed significantly
            if self.volume_manager.process_trade(price, volume, is_buy, trade_time_ms) {
                profile_changed = true;
            }
            
            // Store flag for later broadcast trigger
            if profile_changed {
                self.profile_change_pending = true;
            }
        }

        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        // Process spot pressure for spot trades
        if let TradeType::Spot = trade_type {
            if self.latest_bid > 0.0 && self.latest_ask > 0.0 {
                let _ = self.spot_pressure_calc.process_trade(
                    price,
                    quantity,
                    is_buy,
                    self.latest_bid,
                    self.latest_ask,
                );
            }
        }

        match self.current_interval_time {
            // Same interval: update existing candle
            Some(current_time) if current_time == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    match trade_type {
                        TradeType::Perp => {
                            // Only update OHLC for perp trades
                            self.latest_perp_price = price;
                            candle.high = candle.high.max(price);
                            candle.low = candle.low.min(price);
                            candle.close = price;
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
                            // For spot trades, only update spot price (don't count in tape speed)
                            self.latest_spot_price = price;
                            candle.spot_close = price;
                            
                            let delta = if is_buy {
                                price * quantity
                            } else {
                                -price * quantity
                            };
                            self.current_spot_volume_delta += delta;
                            self.cumulative_spot_volume_delta += delta;
                            // Don't count spot trades in tape speed (only perp trades)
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

                // Keep only last 1440 candles (24 hours of 1-min candles)
                if self.previous_candles.len() > 1440 {
                    let _ = self.previous_candles.remove(0);
                }

                let now = current_unix_time();
                
                // Check if we need to reset VWAP (Monday 13:30 UTC)
                if should_reset_vwap(now, self.last_vwap_reset) {
                    self.vwap_candles.clear();
                    self.last_vwap_reset = now;
                    tracing::info!("VWAP reset at Monday 13:30 UTC (New York session opening)");
                }
                
                // Add to VWAP candles
                self.vwap_candles.push(finalized.clone());
                
                // Keep max 7 days of candles for VWAP (safety limit)
                if self.vwap_candles.len() > 10080 {
                    let _ = self.vwap_candles.remove(0);
                }

                // Compute deviation bands using VWAP candles (weekly reset)
                self.last_computed_bands =
                    super::deviation::calculate_deviation_band(&self.vwap_candles, 2.5);
                
                // Update stochastic engine with new parameters
                self.update_stochastic_parameters();

                // Store the close price before moving finalized
                let finalized_close = finalized.close;

                let total_data = TotalData {
                    candle_open_time,
                    current_time: now,
                    candle: finalized,
                    bands: self.last_computed_bands.clone(),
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
                        premium: if self.latest_spot_price != 0.0 {
                            finalized_close / self.latest_spot_price
                        } else {
                            0.0  // Use 0.0 to indicate no valid premium data yet
                        },
                        relative_premium: 0.0,
                    },
                    spot_pressure: self.spot_pressure_calc.current_pressure(),
                    book_balance: self.current_book_balance.clone(),
                    liquidations: LiquidationDelta {
                        cumulative_delta: self.cumulative_buy_liquidations
                            - self.cumulative_sell_liquidations,
                        buy_liquidations: self.cumulative_buy_liquidations,
                        sell_liquidations: self.cumulative_sell_liquidations.abs(),
                        relative_delta: 0.0,
                    },
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                    tpo: self.get_tpo_summary(),
                    volume_profile: self.get_volume_profile_summary(),
                };

                // Start new candle
                self.start_new_candle(interval_start, price, quantity, is_buy, trade_type);

                Some(total_data)
            }
            // First trade ever: initialize candle
            None => {
                self.start_new_candle(interval_start, price, quantity, is_buy, trade_type);
                None
            }
        }
    }

    /// Helper to start a new candle
    fn start_new_candle(
        &mut self,
        interval_start: u64,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_type: TradeType,
    ) {
        self.current_interval_time = Some(interval_start);
        self.open_interest_at_candle_start = self.latest_open_interest;
        self.current_trade_count = 0;
        self.current_candle_liquidations = 0.0;

        // Count the current trade only if it's a Perp trade
        // (This allows spot trades to initialize candles but only perp trades count for tape speed)
        if let TradeType::Perp = trade_type {
            self.current_trade_count += 1;
        }

        // Calculate deltas for the new trade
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

        // Initialize candle based on trade type
        match trade_type {
            TradeType::Perp => {
                self.latest_perp_price = price;
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    spot_close: self.latest_spot_price,
                    volume: price * quantity,
                });
            }
            TradeType::Spot => {
                self.latest_spot_price = price;
                // For spot-initiated candles, use spot price as initial values if we don't have a perp price yet
                // This avoids huge candles when starting with default values
                let initial_price = if self.latest_perp_price > 0.0 && (self.latest_perp_price - price).abs() < price * 0.1 {
                    // Use perp price if it's valid and within 10% of spot
                    self.latest_perp_price
                } else {
                    // Use spot price as fallback to avoid distortion
                    price
                };
                
                self.current_candle = Some(Candle {
                    open: initial_price,
                    high: initial_price,
                    low: initial_price,
                    close: initial_price,  // Will be overwritten by first perp trade
                    spot_close: self.latest_spot_price,
                    volume: 0.0,  // No perp volume yet
                });
            }
        }
    }
    
    /// Get the TPO profile manager
    pub fn get_tpo_manager(&self) -> Arc<TpoProfileManager> {
        self.tpo_manager.clone()
    }
    
    /// Get the Volume profile manager  
    pub fn get_volume_manager(&self) -> Arc<VolumeProfileManager> {
        self.volume_manager.clone()
    }
    
    /// Check if profile change is pending and reset flag
    pub fn check_profile_change(&mut self) -> bool {
        let changed = self.profile_change_pending;
        self.profile_change_pending = false;
        changed
    }
    
    /// Get the Stochastic engine
    pub fn get_stochastic_engine(&self) -> Arc<StochasticEngine> {
        self.stochastic_engine.clone()
    }
    
    /// Update stochastic engine parameters after each candle completion
    fn update_stochastic_parameters(&self) {
        if let Some(candle) = &self.current_candle {
            let tpo_summary = self.get_tpo_summary();
            let volume_summary = self.get_volume_profile_summary();
            
            self.stochastic_engine.update_parameters(
                candle.close,
                &self.last_computed_bands,
                &TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0, // Will be calculated by buffer
                },
                &PerpImbalance {
                    perp_imbalance: self.cumulative_perp_volume_delta - self.cumulative_spot_volume_delta,
                    relative_perp_imbalance: 0.0,
                    open_interest: self.latest_open_interest,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                },
                &tpo_summary,
                &volume_summary,
            );
        }
    }
}
