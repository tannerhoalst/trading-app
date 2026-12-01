//! Coinbase Exchange USD spot trades.
use super::{http::symbol, json::*, ParsedUpdates};
use crate::domain::{Instrument, MarketKind, Venue};
use serde_json::Value;

pub(crate) fn spot(instrument: Instrument, value: &Value) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    // last_match is a subscription snapshot. Coinbase reports the resting order's side.
    if value["type"] != "match" || !symbol(value, "product_id", instrument.coinbase_spot()) {
        return updates;
    }
    let trade = (|| {
        let buy = match value["side"].as_str()? {
            "sell" => true,
            "buy" => false,
            _ => return None,
        };
        let mut trade = normalized_trade(
            Venue::Coinbase,
            MarketKind::Spot,
            field_f64(value, "price"),
            field_f64(value, "size"),
            buy,
            iso_ms(&value["time"]),
        )?;
        trade.id = Some(field_u64(value, "trade_id")?.to_string());
        Some(trade)
    })();
    if let Some(trade) = trade {
        updates.trades.push(trade);
    } else {
        updates.gaps.push((Venue::Coinbase, MarketKind::Spot));
    }
    updates
}
