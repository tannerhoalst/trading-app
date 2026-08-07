use serde::{Deserialize, Serialize};

/// Origin and fidelity of a metric carried by a historical or live row.
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricSource {
    #[default]
    Unavailable,
    FuturesKline,
    PairedKlines,
    /// Legacy Binance mark/index premium history. Retained only to deserialize old rows.
    PremiumIndexHistory,
    /// Legacy Binance mark/index live observation. Retained only to deserialize old rows.
    #[serde(alias = "mark_index_stream")]
    MarkIndexLive,
    UsdPremiumHistory,
    UsdPremiumLive,
    OpenInterestHistory,
    LiveStream,
    PersistedLive,
}

impl MetricSource {
    #[must_use]
    pub const fn is_available(self) -> bool {
        !matches!(
            self,
            Self::Unavailable | Self::PremiumIndexHistory | Self::MarkIndexLive
        )
    }
}

/// Per-field provenance prevents consumers from treating absent event history as a real zero.
#[derive(Debug, Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DataProvenance {
    pub candle: MetricSource,
    pub bands: MetricSource,
    pub tape_speed: MetricSource,
    pub perp_imbalance: MetricSource,
    pub premium: MetricSource,
    pub open_interest: MetricSource,
    pub spot_pressure: MetricSource,
    pub book_balance: MetricSource,
    pub liquidation_delta: MetricSource,
}

impl DataProvenance {
    #[must_use]
    pub const fn live() -> Self {
        Self {
            candle: MetricSource::LiveStream,
            bands: MetricSource::LiveStream,
            tape_speed: MetricSource::LiveStream,
            perp_imbalance: MetricSource::LiveStream,
            // USD premium is supplied independently by the synchronized cross-venue sampler.
            premium: MetricSource::Unavailable,
            open_interest: MetricSource::LiveStream,
            spot_pressure: MetricSource::LiveStream,
            book_balance: MetricSource::LiveStream,
            liquidation_delta: MetricSource::LiveStream,
        }
    }

    pub fn mark_persisted(&mut self) {
        for source in [
            &mut self.candle,
            &mut self.bands,
            &mut self.tape_speed,
            &mut self.perp_imbalance,
            &mut self.premium,
            &mut self.open_interest,
            &mut self.spot_pressure,
            &mut self.book_balance,
            &mut self.liquidation_delta,
        ] {
            if *source == MetricSource::LiveStream {
                *source = MetricSource::PersistedLive;
            }
        }
    }
}

/// Complete one-minute exchange kline inputs used for deterministic flow reconstruction.
#[derive(Debug, Clone)]
pub struct HistoricalMinute {
    pub open_time_ms: u64,
    pub candle: Candle,
    pub number_of_trades: u64,
    pub taker_buy_quote_volume: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct HistoricalOpenInterest {
    pub timestamp_ms: u64,
    pub value: f64,
}

/// Synchronized cross-venue USD-premium observation expressed in basis points.
#[derive(Debug, Clone, Copy)]
pub struct HistoricalUsdPremium {
    pub timestamp_ms: u64,
    pub basis_bps: f64,
    pub perp_price: f64,
    pub usd_spot_price: f64,
}

/// Price candle with OHLCV data
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub spot_close: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TapeSpeed {
    pub number_of_trades: u64,
    pub relative_tape_speed: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PerpImbalance {
    pub perp_imbalance: f64,
    pub relative_perp_imbalance: f64,
    pub open_interest: f64,
    pub relative_open_interest: f64,
    pub perp_volume_delta: f64,
    pub spot_volume_delta: f64,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct UsdPremium {
    /// Binance BTCUSDT perpetual dislocation from Bitstamp BTC/USD spot, in basis points.
    pub basis_bps: f64,
    /// Causal five-day empirical-percentile score in the inclusive range [-1, 1].
    pub normalized_score: f64,
    /// Binance BTCUSDT perpetual price used for the synchronized observation.
    pub perp_price: f64,
    /// Bitstamp BTC/USD spot price used for the synchronized observation.
    pub usd_spot_price: f64,
}

/// Spot Pressure indicator from PDF - measures cumulative impact of spot trades
/// adjusted for price deviation from mid-price
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SpotPressure {
    pub value: f64,          // Cumulative hybrid delta
    pub relative_value: f64, // Normalized 0-100
    pub volatility_k: f64,   // k = c/σ factor
    pub mid_price: f64,      // Current mid price
}

/// Book Balance indicator - imbalance between buy/sell orders within 5% range
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct BookBalance {
    pub balance_pct: f64,     // -100 to +100, positive = buying pressure
    pub total_bid_value: f64, // Sum of bid values within 5%
    pub total_ask_value: f64, // Sum of ask values within 5%
    pub mid_price: f64,       // Current mid price
}

/// Liquidation Delta - tracks forced position closures
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct LiquidationDelta {
    pub cumulative_delta: f64,  // Cumulative signed liquidation volume
    pub buy_liquidations: f64,  // Total buy-side liquidations
    pub sell_liquidations: f64, // Total sell-side liquidations
    pub relative_delta: f64,    // Normalized -1 to 1
}

/// Complete trading data with all indicators
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TotalData {
    pub candle_open_time: u64,
    pub current_time: u64,
    pub candle: Candle,
    pub bands: DeviationBand,
    pub tape: TapeSpeed,
    pub imbalance: PerpImbalance,
    pub premium: UsdPremium,
    pub spot_pressure: SpotPressure,
    pub book_balance: BookBalance,
    pub liquidations: LiquidationDelta,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
    #[serde(default)]
    pub provenance: DataProvenance,
    /// True when the row contains authoritative OHLCV data but no reconstructed trade-flow metrics.
    #[serde(default)]
    pub price_only: bool,
}
