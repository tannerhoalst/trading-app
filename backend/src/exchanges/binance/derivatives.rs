use crate::domain::derivatives::{FundingObservation, LiquidatedSide, Liquidation};
use crate::exchanges::http::{number, symbol, timestamp};
use serde_json::Value;
pub(crate) fn parse_funding(rate: &Value, info: &Value, now: u64) -> Option<FundingObservation> {
    let (rate, hours) = {
        if !symbol(rate, "symbol", "BTCUSDT") {
            return None;
        }
        // fundingInfo contains only symbols whose default eight-hour interval was adjusted.
        let hours = match info
            .as_array()?
            .iter()
            .find(|item| symbol(item, "symbol", "BTCUSDT"))
        {
            Some(item) => number(item, "fundingIntervalHours")?,
            None => 8.0,
        };
        (number(rate, "lastFundingRate")?, hours)
    };
    FundingObservation::new(rate, hours, now)
}

pub(crate) fn parse_liquidations(value: &Value, _contract_btc: Option<f64>) -> Vec<Liquidation> {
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

    let value = value.get("data").unwrap_or(value);
    if value.get("e").and_then(Value::as_str) == Some("forceOrder") {
        if let Some(order) = value.get("o").filter(|o| symbol(o, "s", "BTCUSDT")) {
            // Executed cumulative quantity, not the original unfilled order quantity.
            add(
                order,
                "T",
                number(order, "ap")
                    .zip(number(order, "z"))
                    .map(|(p, q)| p * q),
                match order.get("S").and_then(Value::as_str) {
                    Some("SELL") => Some(LiquidatedSide::Long),
                    Some("BUY") => Some(LiquidatedSide::Short),
                    _ => None,
                },
            );
        }
    }

    events
}

pub(crate) async fn fetch_funding(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<FundingObservation, String> {
    let now = crate::domain::time::current_unix_time();
    let observation = {
        let base = base_url.trim_end_matches('/');
        let (rate, info) = tokio::try_join!(
            get(
                client,
                format!("{base}/fapi/v1/premiumIndex?symbol=BTCUSDT")
            ),
            get(client, format!("{base}/fapi/v1/fundingInfo"))
        )?;
        parse_funding(&rate, &info, now)
    };
    observation.ok_or_else(|| "missing or invalid BTC funding rate or interval".to_string())
}
use crate::exchanges::http::get;
