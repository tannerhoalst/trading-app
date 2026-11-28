//! Kraken v2 spot and unified derivatives executions. PF contracts use base-asset quantities.
use super::{http::symbol, json::*, ParsedUpdates};
use crate::domain::{funding::FundingObservation, Instrument, MarketKind, Venue};
use serde_json::{json, Value};

pub(crate) fn subscribe(instrument: Instrument, market: MarketKind) -> Value {
    let params = match market {
        MarketKind::Spot => {
            json!({"channel":"trade","symbol":[instrument.kraken_spot()],"snapshot":false})
        }
        MarketKind::Perpetual => {
            json!({"channel":"trade","asset_class":"derivatives","symbol":[instrument.kraken_perp()],"snapshot":false})
        }
    };
    json!({"method":"subscribe","params":params})
}

pub(crate) fn trades(instrument: Instrument, value: &Value, market: MarketKind) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    if value["channel"] != "trade" || value["type"] != "update" {
        return updates;
    }
    let name = match market {
        MarketKind::Spot => instrument.kraken_spot(),
        MarketKind::Perpetual => instrument.kraken_perp(),
    };
    let Some(rows) = value["data"].as_array() else {
        updates.gaps.push((Venue::Kraken, market));
        return updates;
    };
    for row in rows {
        if !symbol(row, "symbol", name) {
            continue;
        }
        let trade = (|| {
            let buy = match row["side"].as_str()? {
                "buy" => true,
                "sell" => false,
                _ => return None,
            };
            let mut trade = normalized_trade(
                Venue::Kraken,
                market,
                field_f64(row, "price"),
                field_f64(row, "qty"),
                buy,
                iso_ms(&row["timestamp"]),
            )?;
            trade.id = Some(field_u64(row, "trade_id")?.to_string());
            Some(trade)
        })();
        if let Some(trade) = trade {
            updates.trades.push(trade);
        } else {
            updates.gaps.push((Venue::Kraken, market));
        }
    }
    updates
}

pub(crate) fn ticker(
    instrument: Instrument,
    value: &Value,
) -> (ParsedUpdates, Option<FundingObservation>) {
    let mut updates = ParsedUpdates::default();
    let row = &value["ticker"];
    let Some(time) = iso_ms(&value["serverTime"]) else {
        return (updates, None);
    };
    if value["result"] != "success"
        || !symbol(row, "symbol", instrument.kraken_perp())
        || row["suspended"] == true
    {
        return (updates, None);
    }
    if let Some(oi) = field_f64(row, "openInterest") {
        updates.open_interest.push((Venue::Kraken, oi, time));
    }
    if let Some(mark) = field_f64(row, "markPrice") {
        updates.perpetual_prices.push((Venue::Kraken, mark, time));
    }
    // The currently applicable hourly rate matches the relativeRate series in Kraken history.
    let rate = field_f64(row, "relativeFundingRate")
        .and_then(|rate| FundingObservation::new(rate, 1.0, time));
    (updates, rate)
}
