use super::{json::*, ParsedUpdates};
use crate::domain::Instrument;
use crate::domain::{MarketKind, Venue};
use serde_json::Value;
pub(crate) fn parse_okx(
    instrument: Instrument,
    value: &Value,
    contract_base: f64,
) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .pointer("/arg/channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inst_id = value
        .pointer("/arg/instId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if inst_id != instrument.okx_spot() && inst_id != instrument.okx_perp() {
        return updates;
    }
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return updates;
    };
    for item in items {
        if item.get("instId").and_then(Value::as_str) != Some(inst_id) {
            continue;
        }
        if channel == "trades" {
            let market = if inst_id.ends_with("-SWAP") {
                MarketKind::Perpetual
            } else {
                MarketKind::Spot
            };
            let quantity = field_f64(item, "sz").map(|size| {
                if matches!(market, MarketKind::Perpetual) {
                    size * contract_base
                } else {
                    size
                }
            });
            if let Some(trade) = normalized_trade(
                Venue::Okx,
                market,
                field_f64(item, "px"),
                quantity,
                item.get("side").and_then(Value::as_str) == Some("buy"),
                field_u64(item, "ts"),
            ) {
                updates.trades.push(trade);
            }
        } else if channel == "open-interest" {
            if let (Some(oi), Some(timestamp)) = (field_f64(item, "oiCcy"), field_u64(item, "ts")) {
                updates.open_interest.push((Venue::Okx, oi, timestamp));
            }
        }
    }
    updates
}

use crate::domain::derivatives::{FundingObservation, LiquidatedSide, Liquidation};
use crate::exchanges::http::{first, number, symbol, timestamp};
pub(crate) fn parse_funding(
    instrument: Instrument,
    rate: &Value,
    _info: &Value,
    now: u64,
) -> Option<FundingObservation> {
    let (rate, hours) = {
        let rate = first(rate)?;
        if !symbol(rate, "instId", instrument.okx_perp()) {
            return None;
        }
        let hours = timestamp(rate, "nextFundingTime")?
            .checked_sub(timestamp(rate, "fundingTime")?)? as f64
            / 3_600_000.0;
        (number(rate, "fundingRate")?, hours)
    };
    FundingObservation::new(rate, hours, now)
}

pub(crate) fn parse_liquidations(
    instrument: Instrument,
    value: &Value,
    contract_base: Option<f64>,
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

    if value.pointer("/arg/channel").and_then(Value::as_str) != Some("liquidation-orders") {
        return events;
    }
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if !symbol(item, "instId", instrument.okx_perp()) {
            continue;
        }
        for detail in item
            .get("details")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            add(
                detail,
                "ts",
                number(detail, "bkPx")
                    .zip(number(detail, "sz"))
                    .zip(contract_base)
                    .map(|((p, q), size)| p * q * size),
                match detail.get("posSide").and_then(Value::as_str) {
                    Some("long") => Some(LiquidatedSide::Long),
                    Some("short") => Some(LiquidatedSide::Short),
                    Some("net") => match detail.get("side").and_then(Value::as_str) {
                        Some("sell") => Some(LiquidatedSide::Long),
                        Some("buy") => Some(LiquidatedSide::Short),
                        _ => None,
                    },
                    _ => None,
                },
            );
        }
    }

    events
}

pub(crate) async fn contract_size(
    instrument: Instrument,
    client: &reqwest::Client,
) -> Result<f64, String> {
    let data: serde_json::Value = client
        .get(format!(
            "https://www.okx.com/api/v5/public/instruments?instType=SWAP&instId={}",
            instrument.okx_perp()
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    contract_size_from_metadata(instrument, &data)
}

fn contract_size_from_metadata(instrument: Instrument, data: &Value) -> Result<f64, String> {
    crate::exchanges::http::check_response(data)?;
    let item = data
        .pointer("/data/0")
        .ok_or("missing OKX contract metadata")?;
    if item["instId"] != instrument.okx_perp()
        || item["ctValCcy"] != instrument.base()
        || item["ctType"] != "linear"
    {
        return Err("unexpected OKX contract units".into());
    }
    let value = item["ctVal"]
        .as_str()
        .and_then(|v| v.parse::<f64>().ok())
        .ok_or("invalid OKX contract value")?;
    let multiplier = item["ctMult"]
        .as_str()
        .and_then(|v| v.parse::<f64>().ok())
        .ok_or("invalid OKX multiplier")?;
    let size = value * multiplier;
    if size.is_finite() && size > 0.0 && size <= instrument.max_open_interest() {
        Ok(size)
    } else {
        Err("invalid base-asset contract size".into())
    }
}

pub(crate) async fn fetch_funding(
    instrument: Instrument,
    client: &reqwest::Client,
) -> Result<FundingObservation, String> {
    let now = crate::domain::time::current_unix_time();
    let observation = {
        let rate = get(
            client,
            format!(
                "https://www.okx.com/api/v5/public/funding-rate?instId={}",
                instrument.okx_perp()
            ),
        )
        .await?;
        parse_funding(instrument, &rate, &Value::Null, now)
    };
    observation.ok_or_else(|| "missing or invalid market funding rate or interval".to_string())
}
use crate::exchanges::http::get;

#[cfg(test)]
mod metadata_tests {
    use super::*;
    #[test]
    fn ethena_contract_metadata_allows_ten_base_units_and_rejects_bitcoin() {
        let data = serde_json::json!({"code":"0","data":[{"instId":"ENA-USDT-SWAP","ctValCcy":"ENA","ctType":"linear","ctVal":"10","ctMult":"1"}]});
        assert_eq!(
            contract_size_from_metadata(Instrument::Ethena, &data).unwrap(),
            10.0
        );
        assert!(contract_size_from_metadata(Instrument::Bitcoin, &data).is_err());
    }
    #[test]
    fn metadata_controls_contract_conversion_and_rejects_other_units() {
        let mut data = serde_json::json!({"code":"0","data":[{"instId":"BTC-USDT-SWAP","ctValCcy":"BTC","ctType":"linear","ctVal":"0.01","ctMult":"2"}]});
        let unit = contract_size_from_metadata(Instrument::Bitcoin, &data).unwrap();
        assert_eq!(unit, 0.02);
        let trades = parse_okx(
            Instrument::Bitcoin,
            &serde_json::json!({"arg":{"channel":"trades","instId":"BTC-USDT-SWAP"},"data":[{"instId":"BTC-USDT-SWAP","px":"100","sz":"5","side":"buy","ts":"1234"}]}),
            unit,
        );
        assert_eq!(trades.trades[0].quantity_base, 0.1);
        data["data"][0]["ctValCcy"] = serde_json::json!("USD");
        assert!(contract_size_from_metadata(Instrument::Bitcoin, &data).is_err());
    }
}
