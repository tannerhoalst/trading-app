//! Coinbase Exchange USD spot and the linear USDC perpetual on Coinbase's Deribit venue.
use super::{http::symbol, json::*, ParsedUpdates};
use crate::domain::{funding::FundingObservation, Instrument, MarketKind, Venue};
use serde_json::{json, Value};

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

pub(crate) fn subscribe_perp(instrument: Instrument) -> Value {
    let name = instrument.deribit_perp();
    json!({"jsonrpc":"2.0","id":1,"method":"public/subscribe","params":{"channels":[format!("trades.{name}.100ms"),format!("ticker.{name}.100ms")]}})
}

pub(crate) fn perp(instrument: Instrument, value: &Value) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let name = instrument.deribit_perp();
    let params = &value["params"];
    let data = &params["data"];
    if params["channel"] == format!("ticker.{name}.100ms") && symbol(data, "instrument_name", name)
    {
        if let Some(time) = field_u64(data, "timestamp") {
            if let Some(oi) = field_f64(data, "open_interest") {
                updates.open_interest.push((Venue::Coinbase, oi, time));
            }
            if let Some(price) = field_f64(data, "mark_price") {
                updates
                    .perpetual_prices
                    .push((Venue::Coinbase, price, time));
            }
        }
    } else if params["channel"] == format!("trades.{name}.100ms") {
        let Some(rows) = data.as_array() else {
            updates.gaps.push((Venue::Coinbase, MarketKind::Perpetual));
            return updates;
        };
        for row in rows {
            if !symbol(row, "instrument_name", name) {
                continue;
            }
            let trade = (|| {
                let buy = match row["direction"].as_str()? {
                    "buy" => true,
                    "sell" => false,
                    _ => return None,
                };
                // Linear contracts already express amount and open interest in base currency.
                let mut trade = normalized_trade(
                    Venue::Coinbase,
                    MarketKind::Perpetual,
                    field_f64(row, "price"),
                    field_f64(row, "amount"),
                    buy,
                    field_u64(row, "timestamp"),
                )?;
                trade.id = Some(row["trade_id"].as_str()?.to_owned());
                Some(trade)
            })();
            if let Some(trade) = trade {
                updates.trades.push(trade);
            } else {
                updates.gaps.push((Venue::Coinbase, MarketKind::Perpetual));
            }
        }
    }
    updates
}

pub(crate) fn funding(instrument: Instrument, value: &Value) -> Option<FundingObservation> {
    let ticker = &value["result"];
    if !symbol(ticker, "instrument_name", instrument.deribit_perp()) || ticker["state"] != "open" {
        return None;
    }
    FundingObservation::new(
        field_f64(ticker, "current_funding")?,
        8.0,
        field_u64(ticker, "timestamp")?,
    )
}
