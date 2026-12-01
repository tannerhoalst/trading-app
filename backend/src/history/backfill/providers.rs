use super::*;

// Retry-After applies to the provider, across feeds and selected markets. Keep it
// outside the selection mutex; queued jobs may defer without reserving capacity.
fn backoffs() -> &'static std::sync::Mutex<HashMap<String, u64>> {
    static BACKOFFS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    BACKOFFS.get_or_init(Default::default)
}
pub(super) fn in_backoff(endpoint: &str) -> bool {
    backoffs()
        .lock()
        .unwrap()
        .get(endpoint)
        .is_some_and(|&until| until > crate::domain::time::current_unix_time())
}
pub(super) fn defer(endpoint: &str, response: &reqwest::Response) {
    let now = crate::domain::time::current_unix_time();
    let until = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            value
                .parse::<u64>()
                .ok()
                .map(|seconds| now.saturating_add(seconds.saturating_mul(1_000)))
                .or_else(|| {
                    DateTime::parse_from_rfc2822(value)
                        .ok()
                        .and_then(|date| u64::try_from(date.timestamp_millis()).ok())
                })
        })
        .unwrap_or(now + 15 * MINUTE)
        .max(now + 15 * MINUTE);
    let mut pending = backoffs().lock().unwrap();
    pending.retain(|_, deadline| *deadline > now);
    pending
        .entry(endpoint.to_owned())
        .and_modify(|deadline| *deadline = (*deadline).max(until))
        .or_insert(until);
}

// Share each provider's request budget across instruments while keeping unrelated venues independent.
type LastRequest = tokio::sync::Mutex<Option<tokio::time::Instant>>;
pub(super) async fn admit(
    pass: Option<&HistoryPass>,
    provider: Provider,
) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    static BINANCE: LastRequest = LastRequest::const_new(None);
    static ARCHIVE: LastRequest = LastRequest::const_new(None);
    static COINBASE: LastRequest = LastRequest::const_new(None);
    static KRAKEN: LastRequest = LastRequest::const_new(None);
    let (budget, delay_ms) = match provider {
        Provider::BinanceRest => (&BINANCE, 1200),
        Provider::CoinbaseRest => (&COINBASE, 250),
        Provider::KrakenRest => (&KRAKEN, 1200),
        _ => (&ARCHIVE, 1200),
    };
    admit_request(pass, budget, delay_ms).await
}

// Public futures market history has a separate host and request policy from Kraken spot.
pub(super) async fn admit_kraken_futures(
    pass: Option<&HistoryPass>,
) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    static FUTURES: LastRequest = LastRequest::const_new(None);
    admit_request(pass, &FUTURES, 400).await
}

async fn admit_request(
    pass: Option<&HistoryPass>,
    budget: &LastRequest,
    delay_ms: u64,
) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    loop {
        let slot = match pass {
            Some(pass) => Some(pass.acquire().await),
            None => None,
        };
        let mut last = budget.lock().await;
        if let Some(previous) = *last {
            tokio::time::sleep_until(previous + Duration::from_millis(delay_ms)).await;
        }
        *last = Some(tokio::time::Instant::now());
        if pass.is_none_or(HistoryPass::is_selected) {
            return slot;
        }
        drop(slot);
    }
}

pub(super) struct Downloader {
    pub(super) hyperliquid: hyperliquid::History,
    official: official::DailyArchives,
    fallback_endpoint: String,
}

impl Default for Downloader {
    fn default() -> Self {
        Self {
            hyperliquid: Default::default(),
            official: Default::default(),
            fallback_endpoint: "https://api.cryptohftdata.com/v1/download".into(),
        }
    }
}

impl Downloader {
    #[cfg(test)]
    pub(super) fn with_endpoint(
        official: official::DailyArchives,
        fallback_endpoint: String,
    ) -> Self {
        Self {
            hyperliquid: Default::default(),
            official,
            fallback_endpoint,
        }
    }
    pub(super) async fn preferred(
        &mut self,
        client: &reqwest::Client,
        source: usize,
        hour: u64,
        unit: f64,
        config: &crate::config::BinanceConfig,
        pass: Option<&HistoryPass>,
    ) -> Option<FileSummary> {
        let spec = sources()[source];
        if !spec.has_official_trades() {
            return None;
        }
        let file = self
            .official
            .load(client, source, hour, unit, config.instrument(), pass)
            .await?;
        metrics::counter!("history_provider_hours_total", "source" => spec.exchange(), "provider" => "official").increment(1);
        Some(file)
    }

    pub(super) async fn hyperliquid_perp(
        &mut self,
        client: &reqwest::Client,
        source: usize,
        hour: u64,
        instrument: Instrument,
        existing: Option<FileSummary>,
        pass: Option<&HistoryPass>,
    ) -> Result<Option<FileSummary>> {
        self.hyperliquid
            .recover(
                client,
                pass,
                &self.fallback_endpoint,
                instrument,
                source,
                hour,
                existing,
            )
            .await
    }

    pub(super) async fn download(
        &mut self,
        client: &reqwest::Client,
        source: usize,
        hour: u64,
        unit: f64,
        config: &crate::config::BinanceConfig,
        pass: Option<&HistoryPass>,
    ) -> Result<Option<FileSummary>> {
        let spec = sources()[source];
        if spec.hyperliquid_perp() {
            return self
                .hyperliquid_perp(client, source, hour, config.instrument(), None, pass)
                .await;
        }
        if let Some(file) = self
            .preferred(client, source, hour, unit, config, pass)
            .await
        {
            return Ok(Some(file));
        }
        let result = download_from(
            client,
            source,
            hour,
            unit,
            config,
            &self.fallback_endpoint,
            pass,
        )
        .await;
        if let Ok(Some(file)) = &result {
            metrics::counter!("history_provider_hours_total", "source" => spec.exchange(), "provider" => match file.provider { Provider::BinanceRest => "binance_rest", Provider::CoinbaseRest | Provider::KrakenRest => "exchange_rest", _ => "cryptohftdata" }).increment(1);
        }
        result
    }
}

#[cfg(test)]
pub(super) async fn download(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    unit: f64,
    binance: &crate::config::BinanceConfig,
) -> Result<Option<FileSummary>> {
    download_from(
        client,
        source,
        hour,
        unit,
        binance,
        "https://api.cryptohftdata.com/v1/download",
        None,
    )
    .await
}

async fn download_from(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    unit: f64,
    binance: &crate::config::BinanceConfig,
    endpoint: &str,
    pass: Option<&HistoryPass>,
) -> Result<Option<FileSummary>> {
    let spec = sources()[source];
    if spec.kind == Kind::Retired {
        return Err("retired archive source".into());
    }
    // An hourly tick archive is much smaller than hundreds of public execution pages.
    // Only use it when Kraken independently confirms the count in every UTC minute.
    if spec.venue == Venue::Kraken as usize
        && !spec.spot
        && spec.kind == Kind::Trades
        && binance.instrument() == Instrument::Bitcoin
    {
        let instrument = binance.instrument();
        let date = DateTime::<Utc>::from_timestamp_millis(hour as i64).ok_or("invalid hour")?;
        let file = format!(
            "kraken_derivatives/{}/{}/{}_trades.parquet",
            date.format("%Y-%m-%d"),
            date.format("%H"),
            instrument.kraken_perp()
        );
        if let Ok(Some(mut summary)) = download_archive(
            client, endpoint, &file, instrument, source, hour, unit, pass,
        )
        .await
        {
            if public_history::check_kraken_counts(client, pass, instrument, &mut summary)
                .await
                .is_ok()
            {
                return Ok(Some(summary));
            }
        }
    }
    if spec.venue >= Venue::Coinbase as usize {
        return public_history::download(client, source, hour, binance.instrument(), pass).await;
    }
    if spec.venue == 0 && spec.kind == Kind::Trades {
        return binance_klines(client, source, hour, binance, pass)
            .await
            .map(Some);
    }
    if spec.venue == 0 && spec.kind == Kind::Oi {
        // The public REST feed has limited retention. A historical study can
        // also consume the timestamped OI observations in the hourly archive.
        if let Ok(file) = binance_open_interest(client, source, hour, binance, pass).await {
            return Ok(Some(file));
        }
    }
    let archive_name = |hour: u64| -> Result<String> {
        let date = DateTime::<Utc>::from_timestamp_millis(hour as i64).ok_or("invalid hour")?;
        Ok(format!(
            "{}/{}/{}/{}_{}.parquet",
            spec.exchange(),
            date.format("%Y-%m-%d"),
            date.format("%H"),
            spec.symbol(binance.instrument()),
            spec.name()
        ))
    };
    let instrument = binance.instrument();
    let Some(mut summary) = download_archive(
        client,
        endpoint,
        &archive_name(hour)?,
        instrument,
        source,
        hour,
        unit,
        pass,
    )
    .await?
    else {
        return Ok(None);
    };

    // The fallback partitions by receipt hour. Binance can publish the final
    // observations after the hour rolls over. Retain verified partial coverage
    // while the adjacent file is unpublished or the provider is unavailable.
    if summary.incomplete_binance_oi() {
        if let Ok(Some(bytes)) =
            archive_bytes(client, endpoint, &archive_name(hour + HOUR)?, pass).await
        {
            let late = tokio::task::spawn_blocking(move || {
                archive::late_oi(instrument, bytes, source, hour, unit)
            })
            .await
            .map_err(|e| e.to_string())?;
            if let Ok(late) = late {
                for (time, minute) in late.minutes {
                    if let std::collections::btree_map::Entry::Vacant(slot) =
                        summary.minutes.entry(time)
                    {
                        slot.insert(minute);
                        summary.observations += 1;
                    }
                }
            }
        }
    }
    Ok(Some(summary))
}

// None means the provider has no file for this hour, not a validated empty archive.
#[allow(clippy::too_many_arguments)]
async fn download_archive(
    client: &reqwest::Client,
    endpoint: &str,
    file: &str,
    instrument: Instrument,
    source: usize,
    hour: u64,
    unit: f64,
    pass: Option<&HistoryPass>,
) -> Result<Option<FileSummary>> {
    let Some(bytes) = archive_bytes(client, endpoint, file, pass).await? else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || decode(instrument, bytes, source, hour, unit))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

pub(super) async fn archive_bytes(
    client: &reqwest::Client,
    endpoint: &str,
    file: &str,
    pass: Option<&HistoryPass>,
) -> Result<Option<Bytes>> {
    // Retry in the work queue after its 15-minute negative-cache interval. Never
    // sleep inside an hourly job or hold the selected-chart slot through backoff.
    {
        if in_backoff(endpoint) {
            return Err("archive provider retry deferred".into());
        }
        let _slot = admit(pass, Provider::CryptoHftData).await;
        if in_backoff(endpoint) {
            return Err("archive provider retry deferred".into());
        }
        let mut response = client
            .get(endpoint)
            .query(&[("file", file)])
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if response.status().as_u16() == 429 || response.status().is_server_error() {
            defer(endpoint, &response);
            return Err(format!(
                "archive HTTP {}; retry deferred to the work queue",
                response.status()
            ));
        }
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        response.error_for_status_ref().map_err(|e| e.to_string())?;
        if response
            .content_length()
            .is_some_and(|size| size > MAX_BYTES as u64)
        {
            return Err("archive exceeds download size limit".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            if bytes.len() + chunk.len() > MAX_BYTES {
                return Err("archive exceeds download size limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Some(Bytes::from(bytes)))
    }
}

async fn binance_klines(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    config: &crate::config::BinanceConfig,
    pass: Option<&HistoryPass>,
) -> Result<FileSummary> {
    let spec = sources()[source];
    let endpoint = if spec.spot {
        format!(
            "{}/api/v3/klines",
            config.spot_api_base_url.trim_end_matches('/')
        )
    } else {
        format!(
            "{}/fapi/v1/klines",
            config.api_base_url.trim_end_matches('/')
        )
    };
    let _slot = admit(pass, Provider::BinanceRest).await;
    let rows: Vec<Vec<serde_json::Value>> = client
        .get(endpoint)
        .query(&[
            ("symbol", config.symbol.clone()),
            ("interval", "1m".to_string()),
            ("startTime", hour.to_string()),
            ("endTime", (hour + HOUR - 1).to_string()),
            ("limit", "60".to_string()),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut file = FileSummary {
        version: CACHE_VERSION,
        hour,
        source,
        unit: 1.0,
        minutes: BTreeMap::new(),
        observations: 0,
        provider: Provider::BinanceRest,
        validation: Default::default(),
    };
    for row in rows {
        let time = row
            .first()
            .and_then(serde_json::Value::as_u64)
            .ok_or("missing Binance candle time")?;
        if time % MINUTE != 0 || !(hour..hour + HOUR).contains(&time) {
            return Err("unaligned Binance candle".into());
        }
        let number = |i: usize| -> Result<f64> {
            row.get(i)
                .and_then(serde_json::Value::as_str)
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| format!("invalid Binance field {i}"))
        };
        let price = number(4)?;
        let volume = number(7)?;
        let buy = number(10)?;
        let (open, high, low) = (number(1)?, number(2)?, number(3)?);
        if price <= 0.0
            || buy > volume
            || low <= 0.0
            || low > open.min(price)
            || high < open.max(price)
        {
            return Err("invalid Binance volume or price".into());
        }
        let minute = Minute {
            trade_count: Some(
                row.get(8)
                    .and_then(serde_json::Value::as_u64)
                    .ok_or("invalid Binance trade count")?,
            ),
            candle: Some(Candle {
                open,
                high,
                low,
                close: price,
                volume,
            }),
            delta: 2.0 * buy - volume,
            volume,
            price: Some(Timed {
                time: time + MINUTE - 1,
                value: price,
            }),
            ..Default::default()
        };
        if file.minutes.insert(time, minute).is_some() {
            return Err("duplicate Binance candle".into());
        }
        file.observations += 1;
    }
    if file.minutes.len() != 60 {
        return Err("incomplete Binance candle hour".into());
    }
    Ok(file)
}

async fn binance_open_interest(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    config: &crate::config::BinanceConfig,
    pass: Option<&HistoryPass>,
) -> Result<FileSummary> {
    let _slot = admit(pass, Provider::BinanceRest).await;
    let rows: Vec<serde_json::Value> = client
        .get(format!(
            "{}/futures/data/openInterestHist",
            config.api_base_url.trim_end_matches('/')
        ))
        .query(&[
            ("symbol", config.symbol.clone()),
            ("period", "5m".to_string()),
            ("startTime", hour.to_string()),
            ("endTime", (hour + HOUR - 1).to_string()),
            ("limit", "500".to_string()),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut file = FileSummary {
        version: CACHE_VERSION,
        hour,
        source,
        unit: 1.0,
        minutes: BTreeMap::new(),
        observations: 0,
        provider: Provider::BinanceRest,
        validation: Default::default(),
    };
    for row in rows {
        if row["symbol"] != config.symbol {
            return Err("wrong Binance OI instrument".into());
        }
        let time = row["timestamp"]
            .as_u64()
            .filter(|t| (hour..hour + HOUR).contains(t) && *t % (5 * MINUTE) == 0)
            .ok_or("invalid Binance OI timestamp")?;
        let value = row["sumOpenInterest"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0 && *v < config.instrument().max_open_interest())
            .ok_or("invalid Binance OI value")?;
        super::archive::remember_oi(file.minutes.entry(time).or_default(), Timed { time, value });
        file.observations += 1;
    }
    if file.minutes.len() != 12 {
        return Err("incomplete Binance OI hour".into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_archives_are_distinct_from_http_and_validation_failures() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let app = axum::Router::new()
            .route(
                "/missing",
                axum::routing::get(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { axum::http::StatusCode::NOT_FOUND }
                }),
            )
            .route(
                "/forbidden",
                axum::routing::get(|| async { axum::http::StatusCode::FORBIDDEN }),
            )
            .route("/invalid", axum::routing::get(|| async { "not parquet" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let source = sources()
            .iter()
            .position(|s| s.venue == 2 && s.kind == Kind::Funding)
            .unwrap();
        let hour = 1_790_812_800_000;
        let missing = download_archive(
            &client,
            &format!("http://{address}/missing"),
            "archive.parquet",
            Instrument::Bitcoin,
            source,
            hour,
            0.01,
            None,
        )
        .await;
        assert!(
            matches!(missing, Ok(None)),
            "404 must not create an empty summary"
        );
        assert_eq!(
            requests.load(Ordering::SeqCst),
            1,
            "404 waits until the next pass rather than retrying immediately"
        );
        for path in ["forbidden", "invalid"] {
            let result = download_archive(
                &client,
                &format!("http://{address}/{path}"),
                "archive.parquet",
                Instrument::Bitcoin,
                source,
                hour,
                0.01,
                None,
            )
            .await;
            assert!(result.is_err(), "{path} must remain an error");
        }
        server.abort();
    }

    #[tokio::test]
    async fn official_klines_retain_number_of_trades_including_zero() {
        let hour = 1_790_812_800_000;
        let rows: Vec<_> = (0..60u64)
            .map(|minute| {
                serde_json::json!([
                    hour + minute * MINUTE,
                    "100",
                    "101",
                    "99",
                    "100",
                    "2",
                    hour + (minute + 1) * MINUTE - 1,
                    "200",
                    minute,
                    "1",
                    "100",
                    "0"
                ])
            })
            .collect();
        let app = axum::Router::new().route(
            "/fapi/v1/klines",
            axum::routing::get(move || async move { axum::Json(rows) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut config = crate::config::Config::default().binance;
        config.api_base_url = format!("http://{address}");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let summary = binance_klines(&client, 0, hour, &config, None)
            .await
            .unwrap();
        server.abort();
        assert_eq!(summary.minutes[&hour].trade_count, Some(0));
        assert_eq!(summary.minutes[&(hour + 59 * MINUTE)].trade_count, Some(59));
    }
    #[tokio::test]
    async fn rate_limited_fallback_defers_retry_and_releases_selected_chart_capacity() {
        let app = axum::Router::new().route(
            "/limited",
            axum::routing::get(|| async {
                (
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", "120")],
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/limited", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let scheduler = HistoryScheduler::new();
        let _btc = scheduler.select(Instrument::Bitcoin);
        let btc = scheduler.begin(Instrument::Bitcoin);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            download_archive(
                &client,
                &endpoint,
                "x.parquet",
                Instrument::Bitcoin,
                5,
                1_790_812_800_000,
                1.0,
                Some(&btc),
            ),
        )
        .await;
        assert!(
            result.unwrap().is_err(),
            "429 must return to the work queue without sleeping for retry-after"
        );
        let _ena = scheduler.select(Instrument::Ethena);
        let ena = scheduler.begin(Instrument::Ethena);
        let slot = tokio::time::timeout(Duration::from_millis(100), ena.acquire())
            .await
            .unwrap();
        drop(slot);
        server.abort();
    }
}
