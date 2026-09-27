use serde::{Deserialize, Serialize};

/// Origin of a value in a historical or live minute row.
#[derive(Debug, Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricSource {
    #[default]
    Unavailable,
    FuturesKline,
    LiveStream,
    PersistedLive,
}

impl MetricSource {
    #[must_use]
    pub const fn is_available(self) -> bool {
        !matches!(self, Self::Unavailable)
    }
}

/// Provenance for the six values consumed by the active terminal.
#[derive(Debug, Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DataProvenance {
    pub candle: MetricSource,
    pub bands: MetricSource,
    pub open_interest: MetricSource,
    pub perp_cvd: MetricSource,
    pub spot_cvd: MetricSource,
    pub premium: MetricSource,
}

impl DataProvenance {
    pub fn mark_persisted(&mut self) {
        for source in [
            &mut self.candle,
            &mut self.bands,
            &mut self.open_interest,
            &mut self.perp_cvd,
            &mut self.spot_cvd,
            &mut self.premium,
        ] {
            if *source == MetricSource::LiveStream {
                *source = MetricSource::PersistedLive;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct HistoricalMinute {
    pub open_time_ms: u64,
    pub candle: Candle,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// Perpetual quote volume.
    pub volume: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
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

fn serialize_finite_f64<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_f64(if value.is_finite() { *value } else { 0.0 })
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct UsdPremium {
    /// OI-weighted aggregate perpetual dislocation from aggregate spot VWAP, in basis points.
    pub basis_bps: f64,
    pub perp_price: f64,
    pub spot_price: f64,
}

/// Derivative observations. Missing history remains unavailable, never fabricated as zero.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct DerivativeMetrics {
    /// Open-interest-weighted decimal funding rate normalized to eight hours.
    pub funding_rate: Option<f64>,
    pub funding_venues: u8,
    /// Reported liquidation quote notional (USD/USDT), summed within this minute.
    pub liquidations: Option<f64>,
    /// Nonnegative quote notionals, classified by the liquidated position (not order side).
    pub long_liquidations: Option<f64>,
    pub short_liquidations: Option<f64>,
    /// Venues observed during this minute; bit positions match Venue.
    pub liquidation_venues: u8,
    /// True if collection started mid-minute or a supported feed was unavailable.
    pub liquidation_partial: bool,
}

/// One-minute state consumed by the current chart and its indicator panes.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TotalData {
    pub candle_open_time: u64,
    pub current_time: u64,
    pub candle: Candle,
    pub bands: DeviationBand,
    pub open_interest: f64,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
    pub premium: UsdPremium,
    #[serde(default)]
    pub derivatives: DerivativeMetrics,
    #[serde(default)]
    pub provenance: DataProvenance,
}
