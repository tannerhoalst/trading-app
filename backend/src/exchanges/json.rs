use crate::domain::{MarketKind, NormalizedTrade, Venue};
use serde_json::Value;
pub(crate) fn normalized_trade(
    venue: Venue,
    market: MarketKind,
    price: Option<f64>,
    quantity_base: Option<f64>,
    is_buy: bool,
    timestamp_ms: Option<u64>,
) -> Option<NormalizedTrade> {
    let trade = NormalizedTrade {
        id: None,
        count: 1,
        venue,
        market,
        price: price?,
        quantity_base: quantity_base?,
        is_buy,
        timestamp_ms: timestamp_ms?,
    };
    trade.is_valid().then_some(trade)
}

pub(crate) fn iso_ms(value: &Value) -> Option<u64> {
    let time = chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    time.timestamp_millis().try_into().ok()
}

pub(crate) fn field_f64(value: &Value, field: &str) -> Option<f64> {
    value.get(field).and_then(value_f64)
}

pub(crate) fn value_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

pub(crate) fn field_u64(value: &Value, field: &str) -> Option<u64> {
    value.get(field).and_then(value_u64)
}

pub(crate) fn value_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}
