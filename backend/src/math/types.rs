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

/// Provenance for the values consumed by the active terminal.
#[derive(Debug, Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DataProvenance {
    pub candle: MetricSource,
    pub bands: MetricSource,
    pub open_interest: MetricSource,
    pub perp_cvd: MetricSource,
    pub spot_cvd: MetricSource,
}

impl DataProvenance {
    pub fn mark_persisted(&mut self) {
        for source in [
            &mut self.candle,
            &mut self.bands,
            &mut self.open_interest,
            &mut self.perp_cvd,
            &mut self.spot_cvd,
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

/// OHLC of observed aggregate BTC open interest within a minute.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct OpenInterestOhlc {
    /// Every included sample had fresh OI from all configured venues. Legacy candles are unverified.
    #[serde(default)]
    pub coverage_complete: bool,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

impl OpenInterestOhlc {
    pub fn new(value: f64) -> Self {
        Self {
            coverage_complete: true,
            open: value,
            high: value,
            low: value,
            close: value,
        }
    }

    pub fn observe(&mut self, value: f64) {
        self.high = self.high.max(value);
        self.low = self.low.min(value);
        self.close = value;
    }
}

/// Aggressive buy minus sell quote notional (USD/USDT), aligned to one candle.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
pub struct TradeDelta {
    pub perp: f64,
    pub spot: f64,
    /// False for the first observed minute after startup or a gap.
    pub complete: bool,
}

/// One-minute state consumed by the current chart and its indicator panes.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TotalData {
    pub candle_open_time: u64,
    pub current_time: u64,
    pub candle: Candle,
    pub bands: DeviationBand,
    pub open_interest: f64,
    #[serde(default)]
    pub open_interest_ohlc: Option<OpenInterestOhlc>,
    #[serde(default)]
    pub trade_delta: Option<TradeDelta>,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
    #[serde(default)]
    pub derivatives: DerivativeMetrics,
    #[serde(default)]
    pub provenance: DataProvenance,
}
