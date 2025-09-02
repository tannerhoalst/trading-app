use serde::Serialize;

/// Price candle with OHLCV data
#[derive(Debug, Clone, Serialize, Default)]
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

/// Spot Pressure indicator from PDF - measures cumulative impact of spot trades
/// adjusted for price deviation from mid-price
#[derive(Debug, Clone, Serialize, Default)]
pub struct SpotPressure {
    pub value: f64,          // Cumulative hybrid delta
    pub relative_value: f64, // Normalized 0-100
    pub volatility_k: f64,   // k = c/σ factor
    pub mid_price: f64,      // Current mid price
}

/// Book Balance indicator - imbalance between buy/sell orders within 5% range
#[derive(Debug, Clone, Serialize, Default)]
pub struct BookBalance {
    pub balance_pct: f64,     // -100 to +100, positive = buying pressure
    pub total_bid_value: f64, // Sum of bid values within 5%
    pub total_ask_value: f64, // Sum of ask values within 5%
    pub mid_price: f64,       // Current mid price
}

/// Liquidation Delta - tracks forced position closures
#[derive(Debug, Clone, Serialize, Default)]
pub struct LiquidationDelta {
    pub cumulative_delta: f64,  // Cumulative signed liquidation volume
    pub buy_liquidations: f64,  // Total buy-side liquidations
    pub sell_liquidations: f64, // Total sell-side liquidations
    pub relative_delta: f64,    // Normalized -1 to 1
}

/// TPO Profile summary for WebSocket transmission
#[derive(Debug, Clone, Serialize, Default)]
pub struct TpoSummary {
    pub poc: f64,           // Point of Control price
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub initial_balance_high: f64,
    pub initial_balance_low: f64,
    pub current_period: char,
    pub total_tpos: u32,
}

/// Volume Profile summary for WebSocket transmission
#[derive(Debug, Clone, Serialize, Default)]
pub struct VolumeProfileSummary {
    pub poc: f64,           // Volume Point of Control
    pub value_area_high: f64,
    pub value_area_low: f64,
    pub total_volume: f64,
    pub delta: f64,         // Total buy - sell volume
    pub high_volume_nodes: Vec<f64>,
    pub low_volume_nodes: Vec<f64>,
}

/// Complete trading data with all indicators
#[derive(Debug, Clone, Serialize)]
pub struct TotalData {
    pub candle_open_time: u64,
    pub current_time: u64,
    pub candle: Candle,
    pub bands: DeviationBand,
    pub tape: TapeSpeed,
    pub imbalance: PerpImbalance,
    pub premium: PremiumIndex,
    pub spot_pressure: SpotPressure,
    pub book_balance: BookBalance,
    pub liquidations: LiquidationDelta,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
    pub tpo: TpoSummary,
    pub volume_profile: VolumeProfileSummary,
}
