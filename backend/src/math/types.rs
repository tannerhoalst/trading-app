use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub spot_close: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviationBand {
    #[serde(serialize_with = "serialize_finite_f64")]
    pub vwap: f64,
    #[serde(serialize_with = "serialize_finite_f64")]
    pub std: f64,
    #[serde(serialize_with = "serialize_finite_f64")]
    pub outer_upper: f64,
    #[serde(serialize_with = "serialize_finite_f64")]
    pub outer_lower: f64,
    #[serde(serialize_with = "serialize_finite_f64")]
    pub inner_upper: f64,
    #[serde(serialize_with = "serialize_finite_f64")]
    pub inner_lower: f64,
}

// Helper function to serialize f64 values, converting NaN/Infinity to 0.0
fn serialize_finite_f64<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if value.is_finite() {
        serializer.serialize_f64(*value)
    } else {
        serializer.serialize_f64(0.0)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TapeSpeed {
    pub number_of_trades: u64,
    pub relative_tape_speed: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PerpImbalance {
    pub perp_imbalance: f64,
    pub relative_perp_imbalance: f64,
    pub open_interest: f64,
    pub relative_open_interest: f64,
    pub perp_volume_delta: f64,
    pub spot_volume_delta: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PremiumIndex {
    pub premium: f64,
    pub relative_premium: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TotalData {
    pub candle_open_time: u64,
    pub current_time: u64,
    pub candle: Candle,
    pub bands: DeviationBand,
    pub tape: TapeSpeed,
    pub imbalance: PerpImbalance,
    pub premium: PremiumIndex,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
}
