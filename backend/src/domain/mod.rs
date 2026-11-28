pub mod instrument;
pub use instrument::Instrument;
pub mod time;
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
    HistoricalArchive,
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
    #[serde(default)]
    pub funding: MetricSource,
    pub candle: MetricSource,
    pub open_interest: MetricSource,
    pub perp_cvd: MetricSource,
    pub spot_cvd: MetricSource,
}

impl DataProvenance {
    pub fn mark_persisted(&mut self) {
        for source in [
            &mut self.funding,
            &mut self.candle,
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

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// Perpetual quote volume.
    pub volume: f64,
}

/// Perpetual executions in common quote-notional units. Each venue is rolled up
/// independently to the requested timeframe before cross-venue weighting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PerpBandBar {
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PerpBandMinute {
    pub venues: [Option<PerpBandBar>; Venue::ALL.len()],
    /// Certified coverage with no executions is a known zero-volume slot.
    pub certified: u8,
    pub archived: u8,
}

impl PerpBandMinute {
    /// Finalized live observations take precedence over archive replacements.
    /// A fresh archive reconstruction can withdraw an invalidated archive observation.
    pub fn merge(
        previous: Option<&Self>,
        incoming: Option<&Self>,
        archive_refresh: bool,
    ) -> Option<Box<Self>> {
        if !archive_refresh && incoming.is_none() {
            return previous.cloned().map(Box::new);
        }
        let mut result = previous.cloned().unwrap_or_default();
        for i in 0..Venue::ALL.len() {
            let bit = 1 << i;
            let archive = result.archived & bit != 0;
            let complete_live = !archive && result.certified & bit != 0;
            let fresh = incoming.and_then(|m| m.venues[i]);
            let certified = incoming.is_some_and(|m| m.certified & bit != 0);
            let fresh_archive = incoming.is_some_and(|m| m.archived & bit != 0);
            if archive_refresh {
                if complete_live || (!archive && !certified && fresh.is_none()) {
                    continue;
                }
            } else if (archive || complete_live) && !certified {
                continue;
            }
            result.venues[i] = fresh;
            result.certified = (result.certified & !bit) | if certified { bit } else { 0 };
            result.archived = (result.archived & !bit) | if fresh_archive { bit } else { 0 };
        }
        (result.certified != 0 || result.venues.iter().any(Option::is_some))
            .then(|| Box::new(result))
    }
}

/// Derivative observations. Missing history remains unavailable, never fabricated as zero.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct FundingMetrics {
    /// Open-interest-weighted decimal funding rate normalized to eight hours.
    pub funding_rate: Option<f64>,
    pub funding_venues: u8,
}

/// OHLC of observed aggregate base-asset open interest within a minute.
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
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
pub struct TradeDelta {
    /// Feeds continuously observed for this entire minute (venue * 2 + spot).
    #[serde(default)]
    pub coverage_mask: u16,
    /// The bounded late-event window has closed. Completeness is independent of finality.
    #[serde(default)]
    pub finalized: bool,
    pub perp: f64,
    pub spot: f64,
    /// Total traded quote notional for the same venues/minute as each delta.
    /// None means an older record did not retain the denominator.
    #[serde(default)]
    pub perp_volume: Option<f64>,
    #[serde(default)]
    pub spot_volume: Option<f64>,
    /// Combined spot/perpetual trade count. None for legacy rows without counts.
    #[serde(default)]
    pub trade_count: Option<u64>,
    /// All twelve feeds covered the minute, with no known gap when it was finalized.
    pub complete: bool,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct MinuteRevisions {
    pub candle: u64,
    pub trades: u64,
}

/// One-minute state consumed by the current chart and its indicator panes.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TotalData {
    /// Validation time of the exchange candle, used to reject an older cached correction.
    #[serde(default)]
    pub candle_checked_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perp_bands: Option<Box<PerpBandMinute>>,
    #[serde(default)]
    pub revisions: MinuteRevisions,
    #[serde(rename = "candle_open_time")]
    pub candle_open_time_secs: u64,
    #[serde(rename = "current_time")]
    pub current_time_ms: u64,
    pub candle: Candle,
    pub open_interest: f64,
    #[serde(default)]
    pub open_interest_ohlc: Option<OpenInterestOhlc>,
    #[serde(default)]
    pub trade_delta: Option<TradeDelta>,
    pub cumulative_perp_volume_delta: f64,
    pub cumulative_spot_volume_delta: f64,
    #[serde(default)]
    #[serde(rename = "derivatives")]
    pub funding: FundingMetrics,
    #[serde(default)]
    pub provenance: DataProvenance,
}

#[derive(
    Debug, Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
// These discriminants are the durable venue and trade-coverage bit positions.
#[repr(u8)]
#[serde(rename_all = "lowercase")]
pub enum Venue {
    Binance,
    Bybit,
    Okx,
    Hyperliquid,
    Coinbase,
    Kraken,
}

impl Venue {
    pub const ALL: [Self; 6] = [
        Self::Binance,
        Self::Bybit,
        Self::Okx,
        Self::Hyperliquid,
        Self::Coinbase,
        Self::Kraken,
    ];
    pub const MASK: u8 = (1 << Self::ALL.len()) - 1;
    pub const TRADE_MASK: u16 = (1 << (Self::ALL.len() * 2)) - 1;

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Binance => "binance",
            Self::Bybit => "bybit",
            Self::Okx => "okx",
            Self::Hyperliquid => "hyperliquid",
            Self::Coinbase => "coinbase",
            Self::Kraken => "kraken",
        }
    }

    #[must_use]
    pub const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub enum MarketKind {
    Spot,
    Perpetual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedTrade {
    /// Exchange identity, scoped by venue and market. Hyperliquid also includes block time.
    pub id: Option<String>,
    /// Number of executions represented by an exchange-aggregated print.
    pub count: u64,
    pub venue: Venue,
    pub market: MarketKind,
    pub price: f64,
    pub quantity_base: f64,
    pub is_buy: bool,
    pub timestamp_ms: u64,
}

impl NormalizedTrade {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.price.is_finite()
            && self.quantity_base.is_finite()
            && self.price > 0.0
            && self.quantity_base > 0.0
            && (self.price * self.quantity_base).is_finite()
            && self.timestamp_ms > 0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AggregateSnapshot {
    pub oi_weighted_perp_price: f64,
    pub open_interest_base: f64,
    /// OI represented by venues that also have a fresh perpetual price for profile placement.
    pub profile_open_interest_base: f64,
    pub perp_venue_count: usize,
    pub open_interest_venue_count: usize,
    pub open_interest_venue_mask: u8,
    pub profile_venue_mask: u8,
    pub venue_open_interest: [VenueOpenInterestSnapshot; Venue::ALL.len()],
}

#[derive(Debug, Clone, Copy)]
pub struct VenueOpenInterestSnapshot {
    pub venue: Venue,
    pub value_base: f64,
    pub age_ms: Option<u64>,
    pub fresh: bool,
}

/// A closing-minute observation. Historical OI is sampled, not reconstructed tick OHLC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HistoricalMoment {
    pub time: u64,
    pub weight: f64,
    pub weighted_price: f64,
}

pub(crate) mod funding;

/// Independent feed availability, even when no aggregate can be calculated.
#[derive(Debug, serde::Serialize)]
pub struct VenueHealth {
    pub venue: Venue,
    pub spot_age_ms: Option<u64>,
    pub perpetual_age_ms: Option<u64>,
    pub open_interest_age_ms: Option<u64>,
    pub spot_fresh: bool,
    pub perpetual_fresh: bool,
    pub open_interest_fresh: bool,
}
