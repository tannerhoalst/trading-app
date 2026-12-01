//! Preserve the serialization and checksums of existing cached fill receipts.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Receipt {
    pub start_ms: u64,
    end_ms: u64,
    coin: String,
    first_block: u64,
    through_block: u64,
    stream_sha256: String,
    candle: VenueCandle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    price_check: Option<PriceCheck>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PriceCheck {
    fill_ohlc: [f64; 4],
    capture_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    venue_executions: Vec<Witness>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Execution {
    block: u64,
    tid: u64,
    time: u64,
    px: f64,
    sz: f64,
    buy: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Witness {
    trade: Execution,
    user: String,
    crossed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct VenueCandle {
    t: u64,
    #[serde(rename = "T")]
    end: u64,
    s: String,
    i: String,
    n: u64,
    o: String,
    h: String,
    l: String,
    c: String,
    v: String,
}
