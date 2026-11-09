//! Exchange-owned daily trade archives, reduced to the same hourly inputs as the fallback.
//! A day is accepted atomically: malformed/truncated files never publish partial summaries.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

mod decode;
#[cfg(test)]
mod tests;

const DAY: u64 = 24 * HOUR;
const MAX_DOWNLOAD: usize = 128 * 1024 * 1024;

#[derive(Default)]
pub(super) struct DailyArchives {
    days: HashMap<(usize, u64), Day>,
}

struct Day {
    checked_at: u64,
    instrument: Instrument,
    unit: f64,
    hours: BTreeMap<u64, FileSummary>,
}

/// OKX trade files follow UTC+8 calendar days; Bybit follows UTC.
fn day_start(hour: u64, venue: usize) -> u64 {
    let offset = if venue == 2 { 8 * HOUR } else { 0 };
    (hour + offset) / DAY * DAY - offset
}

fn date(start: u64, venue: usize) -> String {
    DateTime::<Utc>::from_timestamp_millis((start + if venue == 2 { 8 * HOUR } else { 0 }) as i64)
        .expect("validated archive timestamp")
        .format("%Y-%m-%d")
        .to_string()
}

impl DailyArchives {
    pub(super) async fn load(
        &mut self,
        client: &reqwest::Client,
        source: usize,
        hour: u64,
        unit: f64,
        instrument: Instrument,
        pass: Option<&HistoryPass>,
    ) -> Option<FileSummary> {
        let spec = sources()[source];
        let start = day_start(hour, spec.venue);
        let now = Utc::now().timestamp_millis() as u64;
        self.days.retain(|_, cached| now < cached.checked_at + HOUR);
        if self.days.len() >= 128 {
            if let Some(oldest) = self
                .days
                .iter()
                .min_by_key(|(_, day)| day.checked_at)
                .map(|(&key, _)| key)
            {
                self.days.remove(&oldest);
            }
        }
        if !self
            .days
            .get(&(source, start))
            .is_some_and(|d| d.instrument == instrument && d.unit == unit)
        {
            let result = if start + DAY > Utc::now().timestamp_millis() as u64 {
                Ok(None)
            } else {
                fetch_day(client, source, start, unit, instrument, pass).await
            };
            let hours = match result {
                Ok(Some(hours)) => hours,
                Ok(None) => {
                    tracing::debug!(
                        event = "history.official_missing",
                        source = spec.exchange(),
                        start,
                        "official day unavailable; using hourly fallback"
                    );
                    BTreeMap::new()
                }
                Err(error) => {
                    metrics::counter!("history_official_failures_total", "source" => spec.exchange()).increment(1);
                    tracing::warn!(event = "history.official_rejected", source = spec.exchange(), start, %error,
                        "official day failed validation or download; using hourly fallback");
                    BTreeMap::new()
                }
            };
            self.days.insert(
                (source, start),
                Day {
                    checked_at: now,
                    instrument,
                    unit,
                    hours,
                },
            );
        }
        self.days[&(source, start)].hours.get(&hour).cloned()
    }
}

async fn wait_for_slot(venue: usize) {
    static BYBIT: tokio::sync::Mutex<Option<tokio::time::Instant>> =
        tokio::sync::Mutex::const_new(None);
    static OKX: tokio::sync::Mutex<Option<tokio::time::Instant>> =
        tokio::sync::Mutex::const_new(None);
    let mut last = if venue == 1 {
        BYBIT.lock().await
    } else {
        OKX.lock().await
    };
    if let Some(previous) = *last {
        tokio::time::sleep_until(previous + Duration::from_millis(500)).await;
    }
    *last = Some(tokio::time::Instant::now());
}

/// Missing is distinct from HTTP/decoding failure. Neither fabricates zero-volume data.
async fn get(
    client: &reqwest::Client,
    url: reqwest::Url,
    venue: usize,
    limit: usize,
    pass: Option<&HistoryPass>,
) -> Result<Option<Vec<u8>>> {
    for attempt in 0..2 {
        let slot = loop {
            let slot = match pass {
                Some(pass) => Some(pass.acquire().await),
                None => None,
            };
            wait_for_slot(venue).await;
            // Selection can change during throttling. Reserve the rate budget near
            // the actual send, then recheck admission without another await.
            if pass.is_none_or(HistoryPass::is_selected) {
                break slot;
            }
            drop(slot);
        };
        let mut response = client
            .get(url.clone())
            .header(
                reqwest::header::USER_AGENT,
                concat!(
                    "trading-app/",
                    env!("CARGO_PKG_VERSION"),
                    " historical-backfill"
                ),
            )
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if (status.as_u16() == 429 || status.is_server_error()) && attempt == 0 {
            let delay = response
                .headers()
                .get("retry-after")
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(2)
                .clamp(1, 60);
            drop(response);
            drop(slot);
            tokio::time::sleep(Duration::from_secs(delay)).await;
            continue;
        }
        response
            .error_for_status_ref()
            .map_err(|e| e.without_url().to_string())?;
        if response
            .content_length()
            .is_some_and(|size| size > limit as u64)
        {
            return Err("official response exceeds size limit".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| e.without_url().to_string())?
        {
            if bytes.len() + chunk.len() > limit {
                return Err("official response exceeds size limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(Some(bytes));
    }
    Err("official provider unavailable".into())
}

fn bybit_url(spec: Source, instrument: Instrument, start: u64) -> reqwest::Url {
    let symbol = instrument.symbol();
    let date = date(start, 1);
    let (directory, separator) = if spec.spot {
        ("spot", "_")
    } else {
        ("trading", "")
    };
    format!("https://public.bybit.com/{directory}/{symbol}/{symbol}{separator}{date}.csv.gz")
        .parse()
        .expect("static Bybit URL")
}

fn okx_query(spec: Source, instrument: Instrument, start: u64) -> reqwest::Url {
    let mut url: reqwest::Url = "https://www.okx.com/api/v5/public/market-data-history"
        .parse()
        .unwrap();
    url.query_pairs_mut().extend_pairs([
        ("module", "1".to_owned()),
        (
            "instType",
            if spec.spot { "SPOT" } else { "SWAP" }.to_owned(),
        ),
        (
            if spec.spot {
                "instIdList"
            } else {
                "instFamilyList"
            },
            instrument.okx_spot().to_owned(),
        ),
        ("dateAggrType", "daily".to_owned()),
        ("begin", start.to_string()),
        ("end", start.to_string()),
    ]);
    url
}

fn okx_url(
    bytes: &[u8],
    spec: Source,
    instrument: Instrument,
    start: u64,
) -> Result<Option<reqwest::Url>> {
    #[derive(Deserialize)]
    struct Response {
        code: String,
        data: Vec<Group>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Group {
        date_aggr_type: String,
        details: Vec<Detail>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Detail {
        inst_type: String,
        inst_id: String,
        inst_family: String,
        group_details: Vec<File>,
    }
    #[derive(Deserialize)]
    struct File {
        filename: String,
        url: String,
    }
    let response: Response = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if response.code != "0" {
        return Err(format!("OKX archive API code {}", response.code));
    }
    let expected = format!("{}-trades-{}.zip", spec.symbol(instrument), date(start, 2));
    let mut selected = None;
    for group in response.data {
        if group.date_aggr_type != "daily" {
            return Err("unexpected OKX aggregation".into());
        }
        for detail in group.details {
            let matches = if spec.spot {
                detail.inst_type == "SPOT" && detail.inst_id == instrument.okx_spot()
            } else {
                detail.inst_type == "SWAP" && detail.inst_family == instrument.okx_spot()
            };
            if !matches {
                return Err("unexpected OKX instrument metadata".into());
            }
            for file in detail.group_details {
                if file.filename != expected {
                    continue;
                }
                let url: reqwest::Url = file.url.parse().map_err(|_| "invalid OKX archive URL")?;
                if url.scheme() != "https"
                    || url.host_str() != Some("static.okx.com")
                    || url.port().is_some()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || !url.path().ends_with(&format!("/{expected}"))
                {
                    return Err("unexpected OKX archive URL".into());
                }
                if selected.replace(url).is_some() {
                    return Err("ambiguous OKX archive listing".into());
                }
            }
        }
    }
    Ok(selected)
}

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn fetch_day(
    client: &reqwest::Client,
    source: usize,
    start: u64,
    unit: f64,
    instrument: Instrument,
    pass: Option<&HistoryPass>,
) -> Result<Option<BTreeMap<u64, FileSummary>>> {
    let spec = sources()[source];
    let url = if spec.venue == 1 {
        bybit_url(spec, instrument, start)
    } else {
        let Some(bytes) = get(
            client,
            okx_query(spec, instrument, start),
            2,
            1024 * 1024,
            pass,
        )
        .await?
        else {
            return Ok(None);
        };
        let Some(url) = okx_url(&bytes, spec, instrument, start)? else {
            return Ok(None);
        };
        url
    };
    let Some(bytes) = get(client, url, spec.venue, MAX_DOWNLOAD, pass).await? else {
        return Ok(None);
    };
    let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
    let flag = cancel.0.clone();
    let hours = tokio::task::spawn_blocking(move || {
        decode::compressed(&bytes, source, start, unit, instrument, &flag)
    })
    .await
    .map_err(|e| e.to_string())??;
    tracing::info!(
        event = "history.official_day",
        source = spec.exchange(),
        symbol = instrument.symbol(),
        start,
        hours = hours.len(),
        observations = hours.values().map(|s| s.observations).sum::<usize>(),
        "validated official daily trade archive"
    );
    Ok(Some(hours))
}
