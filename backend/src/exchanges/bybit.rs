use super::{json::*, ParsedUpdates};
use crate::domain::Instrument;
use crate::domain::{MarketKind, Venue};
use serde_json::Value;
pub(crate) fn parse_bybit(
    instrument: Instrument,
    value: &Value,
    market: MarketKind,
) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let topic = value
        .get("topic")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if topic == format!("publicTrade.{}", instrument.symbol()) {
        let Some(items) = value.get("data").and_then(Value::as_array) else {
            return updates;
        };
        for item in items {
            if item.get("s").and_then(Value::as_str) != Some(instrument.symbol()) {
                continue;
            }
            if let Some(trade) = normalized_trade(
                Venue::Bybit,
                market,
                field_f64(item, "p"),
                field_f64(item, "v"),
                item.get("S").and_then(Value::as_str) == Some("Buy"),
                field_u64(item, "T"),
            ) {
                updates.trades.push(trade);
            }
        }
    } else if topic == format!("tickers.{}", instrument.symbol())
        && matches!(market, MarketKind::Perpetual)
    {
        let data = value.get("data").unwrap_or(&Value::Null);
        if data.get("symbol").and_then(Value::as_str) != Some(instrument.symbol()) {
            return updates;
        }
        let timestamp = field_u64(value, "ts").or_else(|| field_u64(data, "ts"));
        if let (Some(oi), Some(timestamp)) = (field_f64(data, "openInterest"), timestamp) {
            updates.open_interest.push((Venue::Bybit, oi, timestamp));
        }
        if let (Some(price), Some(timestamp)) = (field_f64(data, "lastPrice"), timestamp) {
            updates
                .perpetual_prices
                .push((Venue::Bybit, price, timestamp));
        }
    }
    updates
}

use crate::domain::derivatives::{FundingObservation, LiquidatedSide, Liquidation};
use crate::exchanges::http::{number, symbol, timestamp};
pub(crate) fn parse_funding(
    instrument: Instrument,
    rate: &Value,
    _info: &Value,
    now: u64,
) -> Option<FundingObservation> {
    let (rate, hours) = {
        let item = rate.pointer("/result/list/0")?;
        if !symbol(item, "symbol", instrument.symbol()) {
            return None;
        }
        (
            number(item, "fundingRate")?,
            number(item, "fundingIntervalHour")?,
        )
    };
    FundingObservation::new(rate, hours, now)
}

pub(crate) fn parse_liquidations(
    instrument: Instrument,
    value: &Value,
    _contract_base: Option<f64>,
) -> Vec<Liquidation> {
    let mut events = Vec::new();
    let mut add =
        |item: &Value, time_key: &str, notional: Option<f64>, side: Option<LiquidatedSide>| {
            if let (Some(time), Some(notional), Some(side)) =
                (timestamp(item, time_key), notional, side)
            {
                events.push(Liquidation {
                    time,
                    notional,
                    side,
                    key: item.to_string(),
                });
            }
        };

    if value.get("topic").and_then(Value::as_str)
        != Some(format!("allLiquidation.{}", instrument.symbol()).as_str())
    {
        return events;
    }
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if symbol(item, "s", instrument.symbol()) {
            add(
                item,
                "T",
                number(item, "p").zip(number(item, "v")).map(|(p, q)| p * q),
                // Bybit reports POSITION side, opposite to Binance's closing order side.
                match item.get("S").and_then(Value::as_str) {
                    Some("Buy") => Some(LiquidatedSide::Long),
                    Some("Sell") => Some(LiquidatedSide::Short),
                    _ => None,
                },
            );
        }
    }

    events
}

pub(crate) async fn fetch_funding(
    instrument: Instrument,
    client: &reqwest::Client,
) -> Result<FundingObservation, String> {
    let now = crate::domain::time::current_unix_time();
    let observation = {
        let ticker = get(
            client,
            format!(
                "https://api.bybit.com/v5/market/tickers?category=linear&symbol={}",
                instrument.symbol()
            ),
        )
        .await?;
        parse_funding(instrument, &ticker, &Value::Null, now)
    };
    observation.ok_or_else(|| "missing or invalid market funding rate or interval".to_string())
}
use crate::exchanges::http::get;
