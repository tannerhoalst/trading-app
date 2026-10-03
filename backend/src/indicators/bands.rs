//! Shared OI-weighted band formula for live and historical observations.
use crate::domain::DeviationBand;
pub(crate) fn from_moments(
    weight: f64,
    weighted: f64,
    squared: f64,
    multiplier: f64,
) -> DeviationBand {
    if weight <= 0.0 {
        return DeviationBand::default();
    }
    let vwap = weighted / weight;
    let std = (squared / weight - vwap * vwap).max(0.0).sqrt();
    DeviationBand {
        vwap,
        std,
        outer_upper: vwap + multiplier * std,
        outer_lower: vwap - multiplier * std,
        inner_upper: vwap + multiplier * std / 2.0,
        inner_lower: vwap - multiplier * std / 2.0,
    }
}
