use crate::domain::time::{UnixMillis, UnixSeconds};
use crate::domain::{
    Candle, DataProvenance, FundingMetrics, OpenInterestOhlc, TotalData, TradeDelta,
};
use crate::indicators::open_interest_profile::OpenInterestProfileSnapshot;
use serde::Serialize;
use serde_json::Value as JsonValue;

/// Only active chart inputs. Stored legacy counters stay in the persistence model.
#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct ChartMinute {
    candle_open_time: UnixMillis,
    current_time: UnixMillis,
    candle: Candle,
    #[serde(skip_serializing_if = "Option::is_none")]
    perp_bands: Option<Box<crate::domain::PerpBandMinute>>,
    open_interest: f64,
    open_interest_ohlc: Option<OpenInterestOhlc>,
    trade_delta: Option<TradeDelta>,
    funding: FundingMetrics,
    provenance: DataProvenance,
    revisions: crate::domain::MinuteRevisions,
}
impl From<&TotalData> for ChartMinute {
    fn from(row: &TotalData) -> Self {
        Self {
            candle_open_time: UnixSeconds(row.candle_open_time_secs).to_millis(),
            current_time: UnixMillis(row.current_time_ms),
            candle: row.candle.clone(),
            perp_bands: row.perp_bands.clone(),
            open_interest: row.open_interest,
            open_interest_ohlc: row.open_interest_ohlc,
            trade_delta: row.trade_delta,
            funding: row.funding,
            provenance: row.provenance.clone(),
            revisions: row.revisions,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct HistoricalPayload {
    schema_version: u16,
    r#type: String,
    data: Vec<ChartMinute>,
    pub(crate) count: usize,
}

impl HistoricalPayload {
    pub(crate) fn new(data: Vec<crate::domain::TotalData>) -> Self {
        Self {
            schema_version: WS_SCHEMA_VERSION,
            r#type: "historical".into(),
            count: data.len(),
            data: data.iter().map(ChartMinute::from).collect(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum WebSocketMessage {
    #[serde(rename = "candle")]
    CandleUpdate {
        revision: u64,
        time: UnixMillis,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    },
    #[serde(rename = "oi")]
    OpenInterestUpdate {
        time: UnixMillis,
        value: f64,
        ohlc: crate::domain::OpenInterestOhlc,
    },
    #[serde(rename = "cvd")]
    CvdUpdate {
        revision: u64,
        time: UnixMillis,
        trade_delta: Option<crate::domain::TradeDelta>,
    },
    #[serde(rename = "funding")]
    FundingUpdate {
        time: UnixMillis,
        #[serde(flatten)]
        metrics: crate::domain::FundingMetrics,
    },
    #[serde(rename = "open_interest_profile")]
    OpenInterestProfileUpdate {
        #[serde(flatten)]
        profile: OpenInterestProfileSnapshot,
    },
    #[serde(rename = "system")]
    SystemEvent {
        event: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        details: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<JsonValue>,
    },
}

pub const WS_SCHEMA_VERSION: u16 = 19;

#[derive(Serialize)]
struct VersionedMessage<'a> {
    schema_version: u16,
    #[serde(flatten)]
    message: &'a WebSocketMessage,
}

impl WebSocketMessage {
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&VersionedMessage {
            schema_version: WS_SCHEMA_VERSION,
            message: self,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chart_dto_has_explicit_units_and_only_active_fields() {
        let row: TotalData = serde_json::from_value(serde_json::json!({
            "candle_open_time": 60, "current_time": 60_001,
            "candle": {"open": 1, "high": 1, "low": 1, "close": 1, "volume": 0},
            "open_interest": 0, "cumulative_perp_volume_delta": 123, "cumulative_spot_volume_delta": 456,
            "derivatives": {"funding_rate": 0.001, "funding_venues": 15}
        })).unwrap();
        let saved = serde_json::to_value(&row).unwrap();
        assert_eq!(saved["candle_open_time"], 60);
        assert_eq!(saved["derivatives"]["funding_rate"], 0.001);
        let wire = serde_json::to_value(ChartMinute::from(&row)).unwrap();
        assert_eq!(wire["candle_open_time"], 60_000);
        assert_eq!(wire["current_time"], 60_001);
        assert_eq!(wire["funding"]["funding_rate"], 0.001);
        for key in [
            "derivatives",
            "cumulative_perp_volume_delta",
            "cumulative_spot_volume_delta",
        ] {
            assert!(wire.get(key).is_none());
        }
    }
}
