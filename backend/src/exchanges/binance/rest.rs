//! Binance rest.
use super::*;
pub(super) async fn fetch_current_open_interest(ctx: &MarketContext) -> Result<f64> {
    #[derive(Deserialize)]
    struct OpenInterestResponse {
        #[serde(rename = "openInterest")]
        open_interest: String,
    }

    let url = format!(
        "{}/fapi/v1/openInterest?symbol={}",
        ctx.binance.api_base_url.trim_end_matches('/'),
        ctx.binance.symbol
    );
    let endpoint = "/fapi/v1/openInterest";

    // Check rate limit first
    ctx.rate_limiter.acquire(endpoint).await?;

    // Use circuit breaker for API calls
    ctx.api_breaker
        .call(|| async {
            let timer = PerfTimer::new("binance_api_open_interest");
            let start = Instant::now();

            let response = ctx
                .futures_fetcher
                .http_client()
                .get(&url)
                .send()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let status = response.status().as_u16();
            let duration_ms = start.elapsed().as_millis() as f64;

            // Record metrics
            ctx.metrics
                .record_api_request(endpoint, "GET", duration_ms, status);

            // Check for rate limiting response
            if status == 429 {
                return Err(TradingError::RateLimitExceeded(
                    "Binance API rate limit exceeded (1200/60s)".to_string(),
                ));
            }

            if !response.status().is_success() {
                return Err(TradingError::ApiError(format!(
                    "Failed to connect to Binance API: {}",
                    response.status()
                )));
            }

            let data: OpenInterestResponse = response
                .json()
                .await
                .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

            let oi = data.open_interest.parse::<f64>().map_err(|_| {
                TradingError::InvalidTradeData("Invalid open interest value".to_string())
            })?;

            timer.record_histogram("api_request_duration");
            Ok(oi)
        })
        .await
}

pub(super) async fn fetch_open_interest_history(
    ctx: &MarketContext,
    start_time: u64,
    end_time: u64,
) -> Result<Vec<OpenInterestSample>> {
    #[derive(Deserialize)]
    struct OpenInterestHistResponse {
        #[serde(rename = "sumOpenInterest")]
        sum_open_interest: String,
        #[serde(rename = "sumOpenInterestValue")]
        sum_open_interest_value: Option<String>,
        #[serde(rename = "timestamp")]
        timestamp: u64,
    }

    let endpoint = "/futures/data/openInterestHist";
    let mut current_start = start_time;
    let mut samples = Vec::new();

    while current_start <= end_time {
        // Binance returns the most recent records when a requested range exceeds the limit.
        // Bound each page so pagination proceeds from the requested session start.
        let page_end = open_interest_page_end(current_start, end_time);
        let url = format!(
            "{}{}?symbol={}&period=5m&startTime={}&endTime={}&limit=500",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            endpoint,
            ctx.binance.symbol,
            current_start,
            page_end
        );

        ctx.rate_limiter.acquire(endpoint).await?;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let timer = PerfTimer::new("binance_api_open_interest_hist");
                let start = Instant::now();
                ctx.futures_fetcher
                    .require_history_selection(&ctx.binance.symbol)?;
                let response = ctx
                    .futures_fetcher
                    .http_client()
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

                let status = response.status().as_u16();
                let duration_ms = start.elapsed().as_millis() as f64;
                ctx.metrics
                    .record_api_request(endpoint, "GET", duration_ms, status);

                if status == 429 {
                    return Err(TradingError::RateLimitExceeded(
                        "Binance API rate limit exceeded".to_string(),
                    ));
                }
                if !response.status().is_success() {
                    return Err(TradingError::ApiError(format!(
                        "Failed to fetch open interest history: {}",
                        response.status()
                    )));
                }

                let payload: Vec<OpenInterestHistResponse> = response
                    .json()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;

                let mut batch_samples = Vec::with_capacity(payload.len());
                for item in payload {
                    let value = item.sum_open_interest.parse::<f64>().map_err(|_| {
                        TradingError::InvalidTradeData("Invalid open interest value".to_string())
                    })?;
                    let price = item
                        .sum_open_interest_value
                        .as_deref()
                        .and_then(|notional| notional.parse::<f64>().ok())
                        .filter(|notional| notional.is_finite() && *notional > 0.0)
                        .map(|notional| notional / value);
                    batch_samples.push(OpenInterestSample {
                        received_at_ms: current_unix_time(),
                        value,
                        price: price.filter(|_| value > 0.0),
                        timestamp_ms: item.timestamp,
                    });
                }

                timer.record_histogram("api_request_duration");
                Ok(batch_samples)
            })
            .await?;

        if batch.is_empty() {
            break;
        }

        let last_ts = batch
            .last()
            .map(|sample| sample.timestamp_ms)
            .unwrap_or(current_start);
        samples.extend(batch);

        if last_ts >= end_time || last_ts <= current_start {
            break;
        }
        current_start = last_ts.saturating_add(1);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    samples.sort_unstable_by_key(|sample| sample.timestamp_ms);
    samples.dedup_by_key(|sample| sample.timestamp_ms);
    Ok(samples)
}

pub(crate) async fn fetch_futures_price_klines(
    ctx: &MarketContext,
    start_time: u64,
    end_time: u64,
    pass: &crate::history::scheduler::HistoryPass,
) -> Result<Vec<HistoricalMinute>> {
    const ENDPOINT: &str = "/fapi/v1/klines";
    const MINUTE_MS: u64 = 60_000;
    let mut current_start = start_time;
    let mut candles = Vec::new();

    while current_start <= end_time {
        let limit = ((end_time - current_start) / MINUTE_MS + 1).min(1000);
        let url = format!(
            "{}{}?symbol={}&interval=1m&startTime={}&endTime={}&limit={limit}",
            ctx.futures_fetcher.api_base_url().trim_end_matches('/'),
            ENDPOINT,
            ctx.binance.symbol,
            current_start,
            end_time
        );
        ctx.rate_limiter.acquire(ENDPOINT).await?;
        // Recheck selection before each page; an in-flight page may finish after a switch.
        let slot = pass.acquire().await;
        let batch = ctx
            .api_breaker
            .call(|| async {
                let started = Instant::now();
                let response = ctx
                    .futures_fetcher
                    .http_client()
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))?;
                let status = response.status().as_u16();
                ctx.metrics.record_api_request(
                    ENDPOINT,
                    "GET",
                    started.elapsed().as_millis() as f64,
                    status,
                );
                if status == 429 {
                    return Err(TradingError::RateLimitExceeded(
                        "Binance API rate limit exceeded".to_string(),
                    ));
                }
                if !response.status().is_success() {
                    return Err(TradingError::ApiError(format!(
                        "Failed to fetch futures klines: {}",
                        response.status()
                    )));
                }
                response
                    .json::<Vec<Vec<Value>>>()
                    .await
                    .map_err(|e| TradingError::ApiError(format!("Request failed: {}", e)))
            })
            .await?;
        drop(slot);

        if batch.is_empty() {
            break;
        }

        let mut last_open_time = current_start;
        for row in batch {
            let Some(open_time_ms) = row.first().and_then(parse_value_u64) else {
                continue;
            };
            last_open_time = last_open_time.max(open_time_ms);
            if open_time_ms < current_start
                || open_time_ms > end_time
                || !open_time_ms.is_multiple_of(MINUTE_MS)
                || row.get(6).and_then(parse_value_u64) != open_time_ms.checked_add(MINUTE_MS - 1)
            {
                continue;
            }
            let values = (
                row.get(1).and_then(parse_value_f64),
                row.get(2).and_then(parse_value_f64),
                row.get(3).and_then(parse_value_f64),
                row.get(4).and_then(parse_value_f64),
                row.get(7).and_then(parse_value_f64),
            );
            let (Some(open), Some(high), Some(low), Some(close), Some(quote_volume)) = values
            else {
                continue;
            };
            if ![open, high, low, close, quote_volume]
                .iter()
                .all(|n| n.is_finite())
                || open <= 0.0
                || high < open.max(close)
                || low > open.min(close)
                || low <= 0.0
                || quote_volume < 0.0
            {
                continue;
            }
            candles.push(HistoricalMinute {
                open_time_ms,
                candle: crate::domain::Candle {
                    open,
                    high,
                    low,
                    close,
                    volume: quote_volume,
                },
            });
        }

        if last_open_time >= end_time || last_open_time < current_start {
            break;
        }
        current_start = last_open_time.saturating_add(MINUTE_MS);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    candles.sort_unstable_by_key(|minute| minute.open_time_ms);
    candles.dedup_by_key(|minute| minute.open_time_ms);
    Ok(candles)
}

pub(super) async fn backfill_open_interest_range(
    ctx: Arc<MarketContext>,
    open_interest_tx: mpsc::Sender<OpenInterestSample>,
    start_time: u64,
    end_time: u64,
) {
    match fetch_open_interest_history(&ctx, start_time, end_time).await {
        Ok(samples) => {
            if samples.is_empty() {
                return;
            }
            for sample in samples {
                match open_interest_tx.try_send(sample) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "open_interest_backfill").increment(1);
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        report_pipeline_closed(&ctx, "futures_open_interest_backfill");
                        break;
                    }
                }
            }
        }
        Err(TradingError::HistoryNotSelected(_)) => {}
        Err(e) => {
            warn!(event = "recovery.failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", error = %e, "open-interest recovery failed")
        }
    }
}

pub(super) fn spawn_open_interest_backfill_monitor(
    ctx: Arc<MarketContext>,
    open_interest_tx: mpsc::Sender<OpenInterestSample>,
) {
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session
        .tasks
        .clone()
        .service("Binance OI recovery", async move {
            let mut interval =
                tokio::time::interval(Duration::from_secs(BACKFILL_CHECK_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            loop {
                tokio::select! {
                    result = shutdown_rx.changed() => {
                        if result.is_err() || is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    _ = interval.tick() => {}
                }

                if is_shutdown(&shutdown_rx) {
                    break;
                }

                if !ctx.futures_fetcher.history_allowed(&ctx.binance.symbol) {
                    continue;
                }
                let now = current_unix_time();
                let last_update = ctx.session.last_open_interest_ts.load(Ordering::Relaxed);
                if last_update != 0 && now.saturating_sub(last_update) < OPEN_INTEREST_STALE_MS {
                    continue;
                }

                if !should_attempt_backfill(
                    &ctx.session.last_open_interest_backfill_ts,
                    now,
                    OPEN_INTEREST_BACKFILL_COOLDOWN_MS,
                ) {
                    continue;
                }

                let (start_time, end_time) =
                    clamp_backfill_window(last_update, now, OPEN_INTEREST_LOOKBACK_MS);
                if start_time >= end_time {
                    continue;
                }

                backfill_open_interest_range(
                    ctx.clone(),
                    open_interest_tx.clone(),
                    start_time,
                    end_time,
                )
                .await;
            }
        });
}
