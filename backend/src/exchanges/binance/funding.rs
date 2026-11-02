use crate::domain::funding::FundingObservation;
use crate::domain::Instrument;
use crate::exchanges::http::{number, symbol};
use serde_json::Value;
pub(crate) fn parse_funding(
    instrument: Instrument,
    rate: &Value,
    info: &Value,
    now: u64,
) -> Option<FundingObservation> {
    let (rate, hours) = {
        if !symbol(rate, "symbol", instrument.symbol()) {
            return None;
        }
        // fundingInfo contains only symbols whose default eight-hour interval was adjusted.
        let hours = match info
            .as_array()?
            .iter()
            .find(|item| symbol(item, "symbol", instrument.symbol()))
        {
            Some(item) => number(item, "fundingIntervalHours")?,
            None => 8.0,
        };
        (number(rate, "lastFundingRate")?, hours)
    };
    FundingObservation::new(rate, hours, now)
}

pub(crate) async fn fetch_funding(
    instrument: Instrument,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<FundingObservation, String> {
    let now = crate::domain::time::current_unix_time();
    let observation = {
        let base = base_url.trim_end_matches('/');
        let (rate, info) = tokio::try_join!(
            get(
                client,
                format!("{base}/fapi/v1/premiumIndex?symbol={}", instrument.symbol())
            ),
            get(client, format!("{base}/fapi/v1/fundingInfo"))
        )?;
        parse_funding(instrument, &rate, &info, now)
    };
    observation.ok_or_else(|| "missing or invalid market funding rate or interval".to_string())
}
use crate::exchanges::http::get;
