//! Public exchange history for the additional USD/USDC markets. Commit only a finished hour.
use super::*;
use crate::exchanges::json::{field_f64, field_u64, iso_ms, value_f64};
use serde_json::Value;
use std::collections::HashSet;

struct Hour<'a> {
    client: &'a reqwest::Client,
    pass: Option<&'a HistoryPass>,
    instrument: Instrument,
    file: FileSummary,
    ids: HashSet<String>,
}

async fn request_page(
    client: &reqwest::Client,
    pass: Option<&HistoryPass>,
    provider: Provider,
    url: &str,
    params: &[(&str, String)],
) -> Result<Value> {
    let host = reqwest::Url::parse(url)
        .map_err(|e| e.to_string())?
        .origin()
        .ascii_serialization();
    let _slot = if host == "https://futures.kraken.com" {
        providers::admit_kraken_futures(pass).await
    } else {
        providers::admit(pass, provider).await
    };
    if providers::in_backoff(&host) {
        return Err("exchange history is rate limited".into());
    }
    let mut response = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "trading-app-public-history/1.0",
        )
        .query(params)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status().as_u16() == 429 {
        providers::defer(&host, &response);
    }
    response.error_for_status_ref().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err("exchange history page exceeds size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

impl Hour<'_> {
    async fn page(&self, url: &str, params: &[(&str, String)]) -> Result<Value> {
        request_page(self.client, self.pass, self.file.provider, url, params).await
    }

    fn record(&mut self, id: String, time: u64, price: f64, qty: f64, buy: bool) -> Result<()> {
        let notional = price * qty;
        if time < self.file.hour
            || time >= self.file.hour + HOUR
            || !notional.is_finite()
            || price <= 0.0
            || qty <= 0.0
            || notional > 10_000_000_000.0
            || self.ids.len() >= 500_000
            || !self.ids.insert(id)
        {
            return Err("invalid, repeated or excessive historical executions".into());
        }
        let minute = self.file.minutes.entry(time / MINUTE * MINUTE).or_default();
        minute.trade_count = Some(minute.trade_count.unwrap_or_default() + 1);
        minute.volume += notional;
        minute.delta += if buy { notional } else { -notional };
        let range = minute.price_range.get_or_insert([price, price]);
        range[0] = range[0].min(price);
        range[1] = range[1].max(price);
        archive::newest(&mut minute.price, Timed { time, value: price });
        self.file.observations += 1;
        Ok(())
    }

    async fn coinbase(&mut self) -> Result<()> {
        // Seek slightly beyond the hour because matches at a single timestamp may tie. Page trades
        // backwards by contiguous product trade IDs, including one newer ID to verify the boundary.
        let symbol = self.instrument.coinbase_spot();
        let hour = self.file.hour;
        let end = hour + HOUR;
        let anchor = self
            .page(
                &format!(
                    "https://api.coinbase.com/api/v3/brokerage/market/products/{symbol}/ticker"
                ),
                &[
                    ("start", (hour / 1000).to_string()),
                    ("end", ((end + MINUTE) / 1000).to_string()),
                    ("limit", "1".into()),
                ],
            )
            .await?;
        let row = anchor
            .pointer("/trades/0")
            .ok_or("missing Coinbase hourly anchor")?;
        if row["product_id"] != symbol {
            return Err("wrong Coinbase anchor market".into());
        }
        let mut cursor = field_u64(row, "trade_id")
            .and_then(|id| id.checked_add(2))
            .ok_or("invalid Coinbase anchor")?;
        let url = format!("https://api.exchange.coinbase.com/products/{symbol}/trades");
        let mut first = true;
        for _ in 0..501 {
            let page = self
                .page(
                    &url,
                    &[("after", cursor.to_string()), ("limit", "1000".into())],
                )
                .await?;
            let rows = page.as_array().ok_or("invalid Coinbase history page")?;
            if rows.is_empty() {
                return Err("truncated Coinbase page".into());
            }
            for row in rows {
                let id = field_u64(row, "trade_id").ok_or("invalid Coinbase trade ID")?;
                let time = iso_ms(&row["time"]).ok_or("invalid Coinbase trade time")?;
                if id.checked_add(1) != Some(cursor) {
                    return Err("gap in Coinbase history".into());
                }
                cursor = id;
                if first && time < end {
                    return Err("unverified Coinbase upper boundary".into());
                }
                first = false;
                if time >= end {
                    continue;
                }
                if time < hour {
                    return Ok(());
                }
                self.record(
                    id.to_string(),
                    time,
                    field_f64(row, "price").ok_or("missing price")?,
                    field_f64(row, "size").ok_or("missing size")?,
                    side(row["side"].as_str(), "sell", "buy")?,
                )?;
            }
        }
        Err("Coinbase hourly page limit reached".into())
    }

    async fn kraken_spot(&mut self) -> Result<()> {
        let hour = self.file.hour;
        let pair = format!("{}USD", self.instrument.base());
        let key = match self.instrument {
            Instrument::Bitcoin => "XXBTZUSD",
            Instrument::Ethena => "ENAUSD",
        };
        let mut since = hour * 1_000_000 - 1;
        let mut last_row: Option<Value> = None;
        for _ in 0..501 {
            let page = self
                .page(
                    "https://api.kraken.com/0/public/Trades",
                    &[
                        ("pair", pair.clone()),
                        ("since", since.to_string()),
                        ("count", "1000".into()),
                    ],
                )
                .await?;
            let rows = page["result"][key]
                .as_array()
                .ok_or("invalid Kraken spot page")?;
            let mut previous = last_row.as_ref().and_then(|row| row[6].as_u64());
            // Kraken can repeat the final execution at its inclusive nanosecond cursor.
            // Only an identical boundary record can be skipped.
            for (index, row) in rows.iter().enumerate() {
                if index == 0 && last_row.as_ref() == Some(row) {
                    continue;
                }
                let timestamp = value_f64(&row[2]).ok_or("missing trade time")?;
                let time = (timestamp * 1_000.0).floor() as u64;
                let id = row[6].as_u64().ok_or("missing Kraken trade ID")?;
                if previous.is_some_and(|last| last.checked_add(1) != Some(id)) {
                    return Err("gap in Kraken spot executions".into());
                }
                previous = Some(id);
                if time >= hour + HOUR {
                    return Ok(());
                }
                self.record(
                    id.to_string(),
                    time,
                    value_f64(&row[0]).ok_or("missing price")?,
                    value_f64(&row[1]).ok_or("missing size")?,
                    side(row[3].as_str(), "b", "s")?,
                )?;
            }
            last_row = rows.last().cloned();
            let cursor = field_u64(&page["result"], "last").ok_or("missing Kraken cursor")?;
            if cursor <= since || rows.is_empty() {
                return Err("truncated Kraken spot history".into());
            }
            since = cursor;
        }
        Err("Kraken spot hourly page limit reached".into())
    }

    async fn kraken_perp(&mut self, start: u64, end: u64) -> Result<()> {
        let symbol = self.instrument.kraken_perp();
        let url = format!("https://futures.kraken.com/api/history/v3/market/{symbol}/executions");
        let mut cursor = None;
        for _ in 0..1001 {
            let mut params = vec![
                ("since", (start - 1).to_string()),
                ("before", end.to_string()),
                ("sort", "asc".into()),
                ("count", "1000".into()),
            ];
            if let Some(token) = &cursor {
                params.push(("continuation_token", String::clone(token)));
            }
            let page = self.page(&url, &params).await?;
            let rows = page["elements"]
                .as_array()
                .ok_or("invalid Kraken futures page")?;
            for event in rows {
                let row = event
                    .pointer("/event/Execution/execution")
                    .ok_or("missing Kraken execution")?;
                let order = &row["takerOrder"];
                if order["tradeable"] != symbol {
                    return Err("wrong Kraken contract".into());
                }
                let time = field_u64(row, "timestamp").ok_or("missing timestamp")?;
                if time == start - 1 || time == end {
                    continue;
                }
                if !(start..end).contains(&time) {
                    return Err("Kraken execution outside requested interval".into());
                }
                self.record(
                    row["uid"]
                        .as_str()
                        .ok_or("missing execution ID")?
                        .to_owned(),
                    time,
                    field_f64(row, "price").ok_or("missing price")?,
                    field_f64(row, "quantity").ok_or("missing quantity")?,
                    side(order["direction"].as_str(), "Buy", "Sell")?,
                )?;
            }
            let Some(next) = page["continuationToken"].as_str() else {
                return Ok(());
            };
            if rows.is_empty() || Some(next) == cursor.as_deref() {
                return Err("invalid Kraken continuation".into());
            }
            cursor = Some(next.into());
        }
        Err("Kraken futures hourly page limit reached".into())
    }

    async fn kraken_analytics(&mut self, kind: Kind) -> Result<()> {
        let oi = kind == Kind::Oi;
        let dataset = if oi { "open-interest" } else { "funding" };
        let hour = self.file.hour;
        let url = format!(
            "https://futures.kraken.com/api/charts/v1/analytics/{}/{dataset}",
            self.instrument.kraken_perp()
        );
        let page = self
            .page(
                &url,
                &[
                    ("since", (hour / 1000).to_string()),
                    ("to", ((hour + HOUR - 1) / 1000).to_string()),
                    ("interval", "60".into()),
                ],
            )
            .await?;
        let result = &page["result"];
        let times = result["timestamp"]
            .as_array()
            .ok_or("missing analytics timestamps")?;
        let data = if oi {
            &result["data"]
        } else {
            &result["data"]["relativeRate"]
        };
        let rows = data.as_array().ok_or("missing analytics values")?;
        if result["more"] != false || rows.len() != times.len() {
            return Err("truncated Kraken analytics".into());
        }
        for (timestamp, ohlc) in times.iter().zip(rows) {
            let time = timestamp
                .as_u64()
                .and_then(|t| t.checked_mul(if oi { 1000 } else { 1 }))
                .ok_or("invalid analytics time")?;
            let value = value_f64(&ohlc[3])
                .filter(|v| v.is_finite())
                .ok_or("invalid analytics close")?;
            if !(hour..hour + HOUR).contains(&time) || time % MINUTE != 0 {
                return Err("invalid analytics minute".into());
            }
            let close = time + MINUTE - 1;
            let minute = self.file.minutes.entry(time).or_default();
            if oi {
                if value <= 0.0 || value > self.instrument.max_open_interest() {
                    return Err("invalid Kraken OI".into());
                }
                minute.oi = Some(Timed { time: close, value });
            } else {
                if value.abs() > 0.1 {
                    return Err("invalid Kraken relative rate".into());
                }
                minute.funding = Some(Funding {
                    time: close,
                    rate: value,
                    next: 0,
                });
            }
            self.file.observations += 1;
        }
        Ok(())
    }
}
pub(super) async fn check_kraken_counts(
    client: &reqwest::Client,
    pass: Option<&HistoryPass>,
    instrument: Instrument,
    file: &mut FileSummary,
) -> Result<()> {
    let hour = file.hour;
    let url = format!(
        "https://futures.kraken.com/api/charts/v1/analytics/{}/trade-count",
        instrument.kraken_perp()
    );
    let page = request_page(
        client,
        pass,
        Provider::KrakenRest,
        &url,
        &[
            ("since", (hour / 1000).to_string()),
            ("to", ((hour + HOUR - 1) / 1000).to_string()),
            ("interval", "60".into()),
        ],
    )
    .await?;
    let counts = kraken_counts(hour, &page)?;
    let mismatched = mismatched_counts(file, &counts);
    if let (Some(first), Some(last)) = (mismatched.first(), mismatched.last()) {
        let start = hour + *first as u64 * MINUTE;
        let end = hour + (*last as u64 + 1) * MINUTE;
        let mut repair = Hour {
            client,
            pass,
            instrument,
            ids: Default::default(),
            file: FileSummary {
                version: CACHE_VERSION,
                hour,
                source: file.source,
                unit: file.unit,
                provider: Provider::KrakenRest,
                minutes: Default::default(),
                observations: 0,
                validation: Default::default(),
            },
        };
        repair.kraken_perp(start, end).await?;
        file.minutes.retain(|t, _| !(start..end).contains(t));
        file.minutes.extend(repair.file.minutes);
        file.observations = file
            .minutes
            .values()
            .map(|m| m.trade_count.unwrap_or(0) as usize)
            .sum();
    }
    reconcile_counts(file, &counts)
}

fn kraken_counts(hour: u64, page: &Value) -> Result<[u64; 60]> {
    let result = &page["result"];
    let times = result["timestamp"]
        .as_array()
        .ok_or("missing Kraken minute timestamps")?;
    let counts = result["data"]
        .as_array()
        .ok_or("missing Kraken minute counts")?;
    if result["more"] != false || times.len() != 60 || counts.len() != 60 {
        return Err("incomplete Kraken minute counts".into());
    }
    let mut expected = [0; 60];
    for (i, (time, count)) in times.iter().zip(counts).enumerate() {
        if time.as_u64() != Some((hour + i as u64 * MINUTE) / 1000) {
            return Err("invalid Kraken count timestamp".into());
        }
        expected[i] = count.as_u64().ok_or("invalid Kraken count")?;
    }
    Ok(expected)
}

fn mismatched_counts(file: &FileSummary, counts: &[u64; 60]) -> Vec<usize> {
    counts
        .iter()
        .enumerate()
        .filter_map(|(i, &count)| {
            let observed = file
                .minutes
                .get(&(file.hour + i as u64 * MINUTE))
                .map_or(Some(0), |m| m.trade_count);
            (observed != Some(count)).then_some(i)
        })
        .collect()
}

fn reconcile_counts(file: &mut FileSummary, counts: &[u64; 60]) -> Result<()> {
    if !mismatched_counts(file, counts).is_empty() {
        return Err("Kraken archive disagrees with exchange trade counts".into());
    }
    file.fill_empty_trade_minutes();
    Ok(())
}

fn side(value: Option<&str>, buy: &str, sell: &str) -> Result<bool> {
    match value {
        Some(v) if v == buy => Ok(true),
        Some(v) if v == sell => Ok(false),
        _ => Err("unknown execution side".into()),
    }
}

pub(super) async fn download(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    instrument: Instrument,
    pass: Option<&HistoryPass>,
) -> Result<Option<FileSummary>> {
    let spec = sources()[source];
    let provider = match (spec.venue, spec.spot) {
        (4, true) => Provider::CoinbaseRest,
        (5, _) => Provider::KrakenRest,
        _ => return Err("unknown exchange history provider".into()),
    };
    let file = FileSummary {
        version: CACHE_VERSION,
        hour,
        source,
        unit: 1.0,
        minutes: Default::default(),
        observations: 0,
        provider,
        validation: Default::default(),
    };
    let mut job = Hour {
        client,
        pass,
        instrument,
        file,
        ids: HashSet::new(),
    };
    match (spec.venue, spec.kind, spec.spot) {
        (4, Kind::Trades, true) => job.coinbase().await?,
        (5, Kind::Trades, true) => job.kraken_spot().await?,
        (5, Kind::Trades, false) => job.kraken_perp(hour, hour + HOUR).await?,
        (5, Kind::Oi | Kind::Funding, false) => job.kraken_analytics(spec.kind).await?,
        _ => return Ok(None),
    }
    if spec.kind == Kind::Trades
        && !spec.spot
        && job.file.observations == 0
        && !job.file.confirmed_empty()
    {
        check_kraken_counts(client, pass, instrument, &mut job.file).await?;
    }
    Ok((job.file.observations > 0 || job.file.confirmed_empty()).then_some(job.file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_file(hour: u64) -> FileSummary {
        FileSummary {
            version: CACHE_VERSION,
            hour,
            source: 23,
            unit: 1.0,
            minutes: Default::default(),
            observations: 0,
            provider: Provider::KrakenRest,
            validation: Default::default(),
        }
    }

    #[test]
    fn kraken_zero_minutes_require_sixty_matching_exchange_counts() {
        use serde_json::json;
        let hour = 1_790_812_800_000;
        let mut file = test_file(hour);
        let times: Vec<_> = (0..60).map(|m| hour / 1000 + m * 60).collect();
        let mut page = json!({"result":{"timestamp":times,"data":vec![0;60],"more":false}});
        page["result"]["data"][59] = json!(1);
        assert!(reconcile_counts(&mut file, &kraken_counts(hour, &page).unwrap()).is_err());
        assert!(file.minutes.is_empty());
        page["result"]["data"][59] = json!(0);
        reconcile_counts(&mut file, &kraken_counts(hour, &page).unwrap()).unwrap();
        assert!(file.confirmed_empty());
        assert_eq!(file.band_gaps(), 0);
        page["result"]["more"] = json!(true);
        assert!(kraken_counts(hour, &page).is_err());
    }

    #[tokio::test]
    #[ignore = "calls public exchange APIs"]
    async fn public_history_returns_real_hourly_observations() {
        let client = reqwest::Client::new();
        let hour = Utc::now().timestamp_millis() as u64 / HOUR * HOUR - 2 * HOUR;
        for instrument in Instrument::ALL {
            for (source, spec) in sources()
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, s)| s.venue >= 4 && s.kind != Kind::Retired)
            {
                let file = download(&client, source, hour, instrument, None)
                    .await
                    .unwrap_or_else(|e| panic!("{} {}: {e}", spec.exchange(), spec.name()))
                    .expect("nonempty hourly observations");
                assert!(file.observations > 0);
                assert!(file.minutes.keys().all(|t| (hour..hour + HOUR).contains(t)));
                eprintln!(
                    "{} {}: {} observations",
                    spec.exchange(),
                    spec.name(),
                    file.observations
                );
            }
        }
    }
}
