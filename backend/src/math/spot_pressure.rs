use crate::math::types::SpotPressure;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

const DEFAULT_VOLATILITY_WINDOW: usize = 100;
const DEFAULT_VOLATILITY_CONSTANT: f64 = 1.0;

/// Serializable state required to continue the cumulative Pecker spot-pressure metric.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpotPressureSnapshot {
    pub price_history: Vec<f64>,
    pub cumulative_pressure: f64,
    pub mid_price: f64,
    pub volatility_k: f64,
}

/// Calculates Spot Pressure indicator from PDF specification
/// Formula: Signed Volume × (1 + k × Deviation)
/// where k = c / σ (inversely proportional to volatility)
#[derive(Debug, Clone)]
pub struct SpotPressureCalculator {
    price_history: Arc<RwLock<VecDeque<f64>>>,
    cumulative_pressure: Arc<RwLock<f64>>,
    mid_price: Arc<RwLock<f64>>,
    volatility_k: Arc<RwLock<f64>>,
    volatility_window: usize,
    volatility_constant: f64,
}

impl Default for SpotPressureCalculator {
    fn default() -> Self {
        Self::new()
    }
}

impl SpotPressureCalculator {
    pub fn new() -> Self {
        Self::with_config(DEFAULT_VOLATILITY_WINDOW, DEFAULT_VOLATILITY_CONSTANT)
    }

    pub fn with_config(volatility_window: usize, volatility_constant: f64) -> Self {
        Self {
            price_history: Arc::new(RwLock::new(VecDeque::with_capacity(volatility_window))),
            cumulative_pressure: Arc::new(RwLock::new(0.0)),
            mid_price: Arc::new(RwLock::new(0.0)),
            volatility_k: Arc::new(RwLock::new(1.0)),
            volatility_window,
            volatility_constant,
        }
    }

    /// Update mid price (average of best bid and ask)
    pub fn update_mid_price(&self, bid: f64, ask: f64) {
        let mid = (bid + ask) / 2.0;
        *self.mid_price.write() = mid;
    }

    /// Process a spot trade and calculate hybrid delta
    pub fn process_trade(
        &self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        bid: f64,
        ask: f64,
    ) -> SpotPressure {
        // Update mid price
        let mid_price = (bid + ask) / 2.0;
        *self.mid_price.write() = mid_price;

        // Add to price history for volatility calculation
        {
            let mut history = self.price_history.write();
            history.push_back(price);
            if history.len() > self.volatility_window {
                let _ = history.pop_front();
            }
        }

        // Calculate volatility (standard deviation)
        let volatility = self.calculate_volatility();

        // Calculate k = c / σ (inversely proportional to volatility)
        let k = if volatility > 0.0 {
            self.volatility_constant / volatility
        } else {
            1.0
        };
        *self.volatility_k.write() = k;

        // Calculate deviation from mid-price
        let deviation = if mid_price != 0.0 {
            (price - mid_price) / mid_price
        } else {
            0.0
        };

        // Calculate signed volume
        let signed_volume = if is_buy {
            price * quantity
        } else {
            -(price * quantity)
        };

        // Calculate hybrid delta: Signed Volume × (1 + k × Deviation)
        let hybrid_delta = signed_volume * (1.0 + k * deviation);

        // Update cumulative pressure
        {
            let mut cumulative = self.cumulative_pressure.write();
            *cumulative += hybrid_delta;
        }

        SpotPressure {
            value: *self.cumulative_pressure.read(),
            relative_value: 0.0, // Will be calculated by buffer
            volatility_k: k,
            mid_price,
        }
    }

    /// Calculate standard deviation of recent prices
    fn calculate_volatility(&self) -> f64 {
        let history = self.price_history.read();

        if history.len() < 2 {
            return 0.0;
        }

        // Calculate mean
        let mean: f64 = history.iter().sum::<f64>() / history.len() as f64;

        // Calculate variance
        let variance = history
            .iter()
            .map(|&price| {
                let diff = price - mean;
                diff * diff
            })
            .sum::<f64>()
            / history.len() as f64;

        // Return standard deviation
        variance.sqrt()
    }

    /// Get current spot pressure
    pub fn current_pressure(&self) -> SpotPressure {
        SpotPressure {
            value: *self.cumulative_pressure.read(),
            relative_value: 0.0,
            volatility_k: *self.volatility_k.read(),
            mid_price: *self.mid_price.read(),
        }
    }

    /// Reset cumulative pressure (e.g., at session start)
    pub fn reset(&self) {
        *self.cumulative_pressure.write() = 0.0;
        self.price_history.write().clear();
        *self.volatility_k.write() = 1.0;
    }

    #[must_use]
    pub fn snapshot(&self) -> SpotPressureSnapshot {
        SpotPressureSnapshot {
            price_history: self.price_history.read().iter().copied().collect(),
            cumulative_pressure: *self.cumulative_pressure.read(),
            mid_price: *self.mid_price.read(),
            volatility_k: *self.volatility_k.read(),
        }
    }

    /// Restore a checkpoint after the caller has validated its session and schema.
    pub fn restore(&self, snapshot: &SpotPressureSnapshot) -> bool {
        if !snapshot.cumulative_pressure.is_finite()
            || !snapshot.mid_price.is_finite()
            || !snapshot.volatility_k.is_finite()
            || snapshot.volatility_k < 0.0
            || snapshot.price_history.len() > self.volatility_window
            || snapshot
                .price_history
                .iter()
                .any(|price| !price.is_finite() || *price <= 0.0)
        {
            return false;
        }

        *self.price_history.write() = snapshot.price_history.iter().copied().collect();
        *self.cumulative_pressure.write() = snapshot.cumulative_pressure;
        *self.mid_price.write() = snapshot.mid_price;
        *self.volatility_k.write() = snapshot.volatility_k;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spot_pressure_calculation() {
        let calculator = SpotPressureCalculator::new();

        // Simulate trades with increasing volatility
        let trades = vec![
            (100.0, 1.0, true, 99.5, 100.5),   // Buy at mid
            (101.0, 1.0, false, 100.5, 101.5), // Sell above mid
            (99.0, 1.0, true, 98.5, 99.5),     // Buy below mid
            (102.0, 1.0, false, 101.5, 102.5), // Sell well above mid
        ];

        for (price, qty, is_buy, bid, ask) in trades {
            let pressure = calculator.process_trade(price, qty, is_buy, bid, ask);

            // Verify k factor decreases with volatility
            assert!(pressure.volatility_k > 0.0);

            // Verify mid price is calculated correctly
            assert_eq!(pressure.mid_price, (bid + ask) / 2.0);
        }

        // Cumulative pressure should reflect buy/sell imbalance
        let final_pressure = calculator.current_pressure();
        assert_ne!(final_pressure.value, 0.0);
    }

    #[test]
    fn test_volatility_calculation() {
        let calculator = SpotPressureCalculator::new();

        // Add prices with known standard deviation
        for _ in 0..10 {
            let _ = calculator.process_trade(100.0, 1.0, true, 99.5, 100.5);
        }

        // With identical prices, volatility should be 0
        let pressure = calculator.current_pressure();
        assert_eq!(pressure.volatility_k, 1.0); // k = c/0 defaults to 1.0
    }

    #[test]
    fn snapshot_round_trip_preserves_pressure() {
        let original = SpotPressureCalculator::new();
        let _ = original.process_trade(100.0, 2.0, true, 99.0, 101.0);
        let snapshot = original.snapshot();

        let restored = SpotPressureCalculator::new();
        assert!(restored.restore(&snapshot));
        let restored_pressure = restored.current_pressure();
        let original_pressure = original.current_pressure();
        assert_eq!(restored_pressure.value, original_pressure.value);
        assert_eq!(
            restored_pressure.volatility_k,
            original_pressure.volatility_k
        );
        assert_eq!(restored_pressure.mid_price, original_pressure.mid_price);
    }
}
