// src/math/deviation.rs
use crate::math::types::{Candle, DeviationBand};

pub fn calculate_deviation_band(candles: &[Candle], multiplier: f64) -> DeviationBand {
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
