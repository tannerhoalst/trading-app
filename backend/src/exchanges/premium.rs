//! Public REST snapshots pair the venue's own mark and index prices.
use super::http::{first, get, number, symbol, timestamp};
use crate::{
    app::market::MarketContext,
    domain::{premium::PremiumObservation, Instrument, Venue},
};
use serde_json::{json, Value};

pub(crate) async fn fetch(
    client: &reqwest::Client,
    ctx: &MarketContext,
    venue: Venue,
) -> Result<PremiumObservation, String> {
    let instrument = ctx.binance.instrument();
    let request_time = crate::domain::time::current_unix_time();
    let (mark, index) = match venue {
        Venue::Binance => (
            get(
                client,
                format!(
                    "{}/fapi/v1/premiumIndex?symbol={}",
                    ctx.binance.api_base_url.trim_end_matches('/'),
                    instrument.symbol()
                ),
            )
            .await?,
            Value::Null,
        ),
        Venue::Bybit => (
            get(
                client,
                format!(
                    "https://api.bybit.com/v5/market/tickers?category=linear&symbol={}",
                    instrument.symbol()
                ),
            )
            .await?,
            Value::Null,
        ),
        Venue::Okx => tokio::try_join!(
            get(
                client,
                format!(
                    "https://www.okx.com/api/v5/public/mark-price?instType=SWAP&instId={}",
                    instrument.okx_perp()
                )
            ),
            get(
                client,
                format!(
                    "https://www.okx.com/api/v5/market/index-tickers?instId={}",
                    instrument.okx_spot()
                )
            )
        )?,
        Venue::Hyperliquid => {
            let data = client
                .post(&ctx.aggregation.hyperliquid_api_url)
                .json(&json!({"type":"metaAndAssetCtxs"}))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .error_for_status()
                .map_err(|e| e.to_string())?
                .json::<Value>()
                .await
                .map_err(|e| e.to_string())?;
            (data, Value::Null)
        }
    };
    parse(instrument, venue, &mark, &index, request_time)
        .ok_or_else(|| "missing, invalid or misaligned mark/index prices".into())
}

fn parse(
    instrument: Instrument,
    venue: Venue,
    data: &Value,
    index: &Value,
    request_time: u64,
) -> Option<PremiumObservation> {
    let (mark, index, mark_time, index_time) = match venue {
        Venue::Binance => {
            if !symbol(data, "symbol", instrument.symbol()) {
                return None;
            }
            let time = timestamp(data, "time")?;
            (
                number(data, "markPrice")?,
                number(data, "indexPrice")?,
                time,
                time,
            )
        }
        Venue::Bybit => {
            let item = data.pointer("/result/list/0")?;
            if !symbol(item, "symbol", instrument.symbol()) {
                return None;
            }
            let time = timestamp(data, "time")?;
            (
                number(item, "markPrice")?,
                number(item, "indexPrice")?,
                time,
                time,
            )
        }
        Venue::Okx => {
            let (mark, index) = (first(data)?, first(index)?);
            if !symbol(mark, "instId", instrument.okx_perp())
                || !symbol(index, "instId", instrument.okx_spot())
            {
                return None;
            }
            (
                number(mark, "markPx")?,
                number(index, "idxPx")?,
                timestamp(mark, "ts")?,
                timestamp(index, "ts")?,
            )
        }
        Venue::Hyperliquid => {
            let position = data
                .get(0)?
                .get("universe")?
                .as_array()?
                .iter()
                .position(|item| symbol(item, "name", instrument.base()))?;
            let item = data.get(1)?.get(position)?;
            // No exchange timestamp: conservatively date this snapshot to request start.
            (
                number(item, "markPx")?,
                number(item, "oraclePx")?,
                request_time,
                request_time,
            )
        }
    };
    PremiumObservation::new(mark, index, mark_time, index_time)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn venue_snapshots_use_mark_and_reference_not_funding_or_premium_fields() {
        let fixtures = [
            (
                Venue::Binance,
                json!({"symbol":"ENAUSDT","markPrice":"101","indexPrice":"100","time":10000,"lastFundingRate":"0.9"}),
                Value::Null,
            ),
            (
                Venue::Bybit,
                json!({"time":10000,"result":{"list":[{"symbol":"ENAUSDT","markPrice":"101","indexPrice":"100","fundingRate":"0.9"}]}}),
                Value::Null,
            ),
            (
                Venue::Okx,
                json!({"data":[{"instId":"ENA-USDT-SWAP","markPx":"101","ts":"10000"}]}),
                json!({"data":[{"instId":"ENA-USDT","idxPx":"100","ts":"10001"}]}),
            ),
            (
                Venue::Hyperliquid,
                json!([{"universe":[{"name":"BTC"},{"name":"ENA"}]},[{"markPx":"1","oraclePx":"2"},{"markPx":"101","oraclePx":"100","premium":"0.9"}]]),
                Value::Null,
            ),
        ];
        for (venue, data, index) in fixtures {
            let p = parse(Instrument::Ethena, venue, &data, &index, 10000).unwrap();
            assert!((p.ratio().unwrap() - 0.01).abs() < 1e-12);
            if venue != Venue::Hyperliquid {
                assert!(parse(Instrument::Bitcoin, venue, &data, &index, 10000).is_none());
            }
        }
        let mark = json!({"data":[{"instId":"BTC-USDT-SWAP","markPx":"100","ts":"10000"}]});
        for index in [
            json!({"data":[{"instId":"ENA-USDT","idxPx":"100","ts":"10000"}]}),
            json!({"data":[{"instId":"BTC-USDT","idxPx":"100","ts":"16000"}]}),
        ] {
            assert!(parse(Instrument::Bitcoin, Venue::Okx, &mark, &index, 10000).is_none());
        }
    }
}
