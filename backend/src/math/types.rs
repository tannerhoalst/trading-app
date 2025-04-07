use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Candle {
    pub time: u64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub spot_close: f64,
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
pub struct PremiumIndex {
    pub time: u64,
    pub premium: f64,
    pub relative_premium: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TotalData {
    pub candle: Candle,
    pub bands: DeviationBand,
    pub tape: TapeSpeed,
    pub imbalance: PerpImbalance,
    pub premium: PremiumIndex,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
}
