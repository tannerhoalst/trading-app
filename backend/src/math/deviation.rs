// src/math/deviation.rs
use crate::math::types::{Candle, DeviationBand};

pub fn calculate_deviation_band(candles: &[Candle], multiplier: f64) -> DeviationBand {
    // Return default values if no candles or all have zero volume
    if candles.is_empty() {
        return DeviationBand {
            vwap: 0.0,
            std: 0.0,
            outer_upper: 0.0,
            outer_lower: 0.0,
            inner_upper: 0.0,
            inner_lower: 0.0,
        };
    }

    let mut sum_weights = 0.0;
    let mut sum_weighted_price = 0.0;
    let mut sum_weighted_squared = 0.0;

    // Calculate VWAP and prepare for standard deviation
    for candle in candles {
        let typical_price = (candle.high + candle.low + candle.close) / 3.0;
        let weight = candle.volume;

        sum_weights += weight;
        sum_weighted_price += typical_price * weight;
        sum_weighted_squared += typical_price * typical_price * weight;
    }

    // Handle case where all volumes are zero
    if sum_weights == 0.0 {
        return DeviationBand {
            vwap: 0.0,
            std: 0.0,
            outer_upper: 0.0,
            outer_lower: 0.0,
            inner_upper: 0.0,
            inner_lower: 0.0,
        };
    }

    let vwap = sum_weighted_price / sum_weights;

    // Calculate standard deviation using the formula: sqrt(E[X^2] - E[X]^2)
    let variance = (sum_weighted_squared / sum_weights) - (vwap * vwap);
    let std = if variance > 0.0 { variance.sqrt() } else { 0.0 };

    let outer_upper = vwap + multiplier * std;
    let outer_lower = vwap - multiplier * std;
    let inner_upper = (vwap + outer_upper) / 2.0;
    let inner_lower = (vwap + outer_lower) / 2.0;

    DeviationBand {
        vwap: if vwap.is_finite() { vwap } else { 0.0 },
        std: if std.is_finite() { std } else { 0.0 },
        outer_upper: if outer_upper.is_finite() {
            outer_upper
        } else {
            0.0
        },
        outer_lower: if outer_lower.is_finite() {
            outer_lower
        } else {
            0.0
        },
        inner_upper: if inner_upper.is_finite() {
            inner_upper
        } else {
            0.0
        },
        inner_lower: if inner_lower.is_finite() {
            inner_lower
        } else {
            0.0
        },
    }
}
