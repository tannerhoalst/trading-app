use super::*;

// Shared by all market workers, including official Binance backfill requests. New
// coins must not multiply the anonymous archive provider's 60 requests/minute limit.
async fn wait_for_request_slot() {
    static LAST: tokio::sync::Mutex<Option<tokio::time::Instant>> =
        tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    if let Some(previous) = *last {
        tokio::time::sleep_until(previous + Duration::from_millis(1_200)).await;
    }
    *last = Some(tokio::time::Instant::now());
}

pub(super) async fn download(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    unit: f64,
    binance: &crate::config::BinanceConfig,
) -> Result<Option<FileSummary>> {
    let spec = sources()[source];
    if spec.kind == Kind::Retired {
        return Err("retired archive source".into());
    }
    if spec.venue == 0 && spec.kind == Kind::Trades {
        return binance_klines(client, source, hour, binance)
            .await
            .map(Some);
    }
    if spec.venue == 0 && spec.kind == Kind::Oi {
        return binance_open_interest(client, source, hour, binance)
            .await
            .map(Some);
    }
    let date = DateTime::<Utc>::from_timestamp_millis(hour as i64).ok_or("invalid hour")?;
    let file = format!(
        "{}/{}/{}/{}_{}.parquet",
        spec.exchange(),
        date.format("%Y-%m-%d"),
        date.format("%H"),
        spec.symbol(binance.instrument()),
        spec.name()
    );
    download_archive(
        client,
        "https://api.cryptohftdata.com/v1/download",
        &file,
        binance.instrument(),
        source,
        hour,
        unit,
    )
    .await
}

// None means the provider has no file for this hour, not a validated empty archive.
async fn download_archive(
    client: &reqwest::Client,
    endpoint: &str,
    file: &str,
    instrument: Instrument,
    source: usize,
    hour: u64,
    unit: f64,
) -> Result<Option<FileSummary>> {
    // One worker, including retries, stays below the anonymous 60 requests/minute limit.
    for attempt in 0..3 {
        wait_for_request_slot().await;
        let mut response = client
            .get(endpoint)
            .query(&[("file", file)])
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if response.status().as_u16() == 429 || response.status().is_server_error() {
            let wait = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(10 << attempt)
                .clamp(1, 120);
            tokio::time::sleep(Duration::from_secs(wait)).await;
            continue;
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
        return tokio::task::spawn_blocking(move || {
            decode(instrument, Bytes::from(bytes), source, hour, unit)
        })
        .await
        .map_err(|e| e.to_string())?
        .map(Some);
    }
    Err("archive provider unavailable after retries".into())
}

async fn binance_klines(
    client: &reqwest::Client,
    source: usize,
    hour: u64,
    config: &crate::config::BinanceConfig,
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
    wait_for_request_slot().await;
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
) -> Result<FileSummary> {
    wait_for_request_slot().await;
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
        let summary = binance_klines(&client, 0, hour, &config).await.unwrap();
        server.abort();
        assert_eq!(summary.minutes[&hour].trade_count, Some(0));
        assert_eq!(summary.minutes[&(hour + 59 * MINUTE)].trade_count, Some(59));
    }
}
