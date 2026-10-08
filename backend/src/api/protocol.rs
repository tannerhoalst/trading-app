use crate::indicators::open_interest_profile::OpenInterestProfileSnapshot;
use serde::Serialize;
use serde_json::Value as JsonValue;
#[derive(Debug, Serialize)]
pub(crate) struct HistoricalPayload {
    schema_version: u16,
    r#type: String,
    data: Vec<crate::domain::TotalData>,
    pub(crate) count: usize,
}

impl HistoricalPayload {
    pub(crate) fn new(data: Vec<crate::domain::TotalData>) -> Self {
        Self {
            schema_version: WS_SCHEMA_VERSION,
            r#type: "historical".into(),
            count: data.len(),
            data,
        }
    }
}
pub(crate) fn historical_payload(data: Vec<crate::domain::TotalData>) -> Option<HistoricalPayload> {
    (!data.is_empty()).then(|| HistoricalPayload::new(data))
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum WebSocketMessage {
    #[serde(rename = "candle")]
    CandleUpdate {
        time: u64,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    },
    #[serde(rename = "oi")]
    OpenInterestUpdate {
        time: u64,
        value: f64,
        ohlc: crate::domain::OpenInterestOhlc,
    },
    #[serde(rename = "cvd")]
    CvdUpdate {
        time: u64,
        trade_delta: Option<crate::domain::TradeDelta>,
        perp_cvd: f64,
        spot_cvd: f64,
    },
    #[serde(rename = "derivatives")]
    DerivativesUpdate {
        time: u64,
        #[serde(flatten)]
        metrics: crate::domain::DerivativeMetrics,
    },
    #[serde(rename = "bands")]
    BandsUpdate {
        time: u64,
        band_moment: Option<crate::domain::BandMoment>,
        vwap: f64,
        std: f64,
        outer_upper: f64,
        outer_lower: f64,
        inner_upper: f64,
        inner_lower: f64,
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

pub const WS_SCHEMA_VERSION: u16 = 14;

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
