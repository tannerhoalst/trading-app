use super::{json::*, ParsedUpdates};
use crate::domain::Instrument;
use crate::domain::{time::current_unix_time, MarketKind, Venue};
use serde_json::{json, Value};
use std::time::Duration;
use tracing::warn;
pub(crate) fn parse_hyperliquid(
    instrument: Instrument,
    value: &Value,
    spot_coin: &str,
) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if channel == "trades" {
        let Some(items) = value.get("data").and_then(Value::as_array) else {
            return updates;
        };
        for item in items {
            let coin = item.get("coin").and_then(Value::as_str).unwrap_or_default();
            let market = if coin == spot_coin {
                MarketKind::Spot
            } else if coin == instrument.base() {
                MarketKind::Perpetual
            } else {
                continue;
            };
            if !matches!(item.get("side").and_then(Value::as_str), Some("B" | "A")) {
                updates.gaps.push((Venue::Hyperliquid, market));
                continue;
            }
            if let Some(mut trade) = normalized_trade(
                Venue::Hyperliquid,
                market,
                field_f64(item, "px"),
                field_f64(item, "sz"),
                item.get("side").and_then(Value::as_str) == Some("B"),
                field_u64(item, "time"),
            ) {
                trade.id = item.get("tid").and_then(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                });
                trade.id = trade.id.map(|id| format!("{}:{id}", trade.timestamp_ms));
                updates.trades.push(trade);
            } else {
                updates.gaps.push((Venue::Hyperliquid, market));
            }
        }
    } else if channel == "activeAssetCtx" {
        let data = value.get("data").unwrap_or(&Value::Null);
        if data.get("coin").and_then(Value::as_str) != Some(instrument.base()) {
            return updates;
        }
        let ctx = data.get("ctx").unwrap_or(&Value::Null);
        let timestamp = field_u64(value, "time")
            .or_else(|| field_u64(data, "time"))
            .unwrap_or_else(current_unix_time);
        if let Some(oi) = field_f64(ctx, "openInterest") {
            updates
                .open_interest
                .push((Venue::Hyperliquid, oi, timestamp));
        }
        if let Some(price) = field_f64(ctx, "markPx").or_else(|| field_f64(ctx, "midPx")) {
            updates
                .perpetual_prices
                .push((Venue::Hyperliquid, price, timestamp));
        }
    }
    updates
}

pub(crate) async fn resolve_hyperliquid_spot(
    instrument: Instrument,
    config: &crate::config::AggregationConfig,
) -> String {
    let fallback = if instrument == Instrument::Bitcoin {
        config.hyperliquid_btc_spot_coin.clone()
    } else {
        String::new()
    };
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            warn!(symbol = instrument.symbol(), venue = "hyperliquid", market = "spot", %error, %fallback, "could not build Hyperliquid metadata client; using configured spot fallback");
            return fallback;
        }
    };
    let response = match client
        .post(&config.hyperliquid_api_url)
        .json(&json!({"type":"spotMeta"}))
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            warn!(symbol = instrument.symbol(), venue = "hyperliquid", market = "spot", %error, %fallback, "Hyperliquid spot metadata unavailable; using configured spot fallback");
            return fallback;
        }
    };
    let metadata = match response.json::<Value>().await {
        Ok(metadata) => metadata,
        Err(error) => {
            warn!(symbol = instrument.symbol(), venue = "hyperliquid", market = "spot", %error, %fallback, "invalid Hyperliquid spot metadata; using configured spot fallback");
            return fallback;
        }
    };
    let Some(spot_coin) = hyperliquid_spot_coin(instrument, &metadata) else {
        warn!(symbol = instrument.symbol(), venue = "hyperliquid", market = "spot", %fallback, "Hyperliquid base/USDC market missing from metadata; using configured fallback");
        return fallback;
    };
    tracing::debug!(symbol = instrument.symbol(), venue = "hyperliquid", market = "spot", %spot_coin, "spot market resolved");
    spot_coin
}

pub(crate) fn hyperliquid_spot_coin(instrument: Instrument, metadata: &Value) -> Option<String> {
    let tokens = metadata.get("tokens").and_then(Value::as_array)?;
    let quote_index = tokens.iter().find_map(|token| {
        (token.get("name").and_then(Value::as_str) == Some("USDC"))
            .then(|| token.get("index").and_then(Value::as_u64))
            .flatten()
    })?;
    // Match exact asset names: UBTC/UENA, never substring matches such as HYENA.
    let token_index = [instrument.hyperliquid_spot_token(), instrument.base()]
        .into_iter()
        .find_map(|candidate| {
            tokens.iter().find_map(|token| {
                (token.get("name").and_then(Value::as_str) == Some(candidate))
                    .then(|| token.get("index").and_then(Value::as_u64))
                    .flatten()
            })
        })?;
    metadata
        .get("universe")
        .and_then(Value::as_array)
        .and_then(|universe| {
            universe.iter().find_map(|market| {
                let market_tokens = market.get("tokens")?.as_array()?;
                (market_tokens.first().and_then(Value::as_u64) == Some(token_index)
                    && market_tokens.get(1).and_then(Value::as_u64) == Some(quote_index))
                .then(|| {
                    market
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .flatten()
            })
        })
}

use crate::domain::funding::FundingObservation;
use crate::exchanges::http::{number, symbol};
pub(crate) fn parse_funding(
    instrument: Instrument,
    rate: &Value,
    _info: &Value,
    now: u64,
) -> Option<FundingObservation> {
    let (rate, hours) = {
        let index = rate
            .get(0)?
            .get("universe")?
            .as_array()?
            .iter()
            .position(|item| symbol(item, "name", instrument.base()))?;
        let item = rate.get(1)?.get(index)?;
        (number(item, "funding")?, 1.0)
    };
    FundingObservation::new(rate, hours, now)
}

pub(crate) async fn fetch_funding(
    instrument: Instrument,
    client: &reqwest::Client,
    api_url: &str,
) -> Result<FundingObservation, String> {
    let now = crate::domain::time::current_unix_time();
    let observation = {
        let data = client
            .post(api_url)
            .json(&json!({"type":"metaAndAssetCtxs"}))
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json::<Value>()
            .await
            .map_err(|e| e.to_string())?;
        parse_funding(instrument, &data, &Value::Null, now)
    };
    observation.ok_or_else(|| "missing or invalid market funding rate or interval".to_string())
}
