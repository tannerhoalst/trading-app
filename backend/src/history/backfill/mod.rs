//! Bounded, resumable reconstruction of displayed indicators and hidden CVD warmup history.
//! Archive data never enters the live collectors or their cumulative trade counters.
use crate::domain::HistoricalMoment;
use crate::domain::Instrument;
use crate::history::scheduler::{HistoryPass, HistoryScheduler};

use crate::{
    api::publish::broadcast_historical_snapshot,
    app::market::MarketContext,
    domain::{Candle, DataProvenance, MetricSource, OpenInterestOhlc, TotalData, TradeDelta},
    storage::minute_buffer::PRICE_HISTORY_MINUTES,
};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use parquet::{
    file::reader::{FileReader, SerializedFileReader},
    record::{Field, Row},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

mod archive;
mod cache;
mod providers;
mod reconstruct;
use crate::exchanges::okx::contract_size;
use archive::decode;
use cache::{cache_path, cached_contract_size, save_cache};
use providers::download;
use reconstruct::reconstruct;
#[cfg(test)]
mod tests;
#[cfg(test)]
use archive::{summarize, timestamp};
#[cfg(test)]
use cache::read_cache;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const BACKFILL_WINDOW: u64 = 14 * 24 * HOUR;
const TRADE_BACKFILL_WINDOW: u64 = PRICE_HISTORY_MINUTES as u64 * MINUTE;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const CACHE_VERSION: u8 = 4;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Trades,
    Oi,
    Funding,
    Liquidations,
}
#[derive(Clone, Copy, Debug)]
struct Source {
    venue: usize,
    spot: bool,
    kind: Kind,
}
impl Source {
    fn exchange(self) -> &'static str {
        match (self.venue, self.spot) {
            (0, true) => "binance_spot",
            (0, false) => "binance_futures",
            (1, true) => "bybit_spot",
            (1, false) => "bybit",
            (2, true) => "okx_spot",
            (2, false) => "okx_futures",
            (3, true) => "hyperliquid_spot",
            _ => "hyperliquid_futures",
        }
    }
    fn symbol(self, instrument: Instrument) -> &'static str {
        match (self.venue, self.spot) {
            (2, true) => instrument.okx_spot(),
            (2, false) => instrument.okx_perp(),
            (3, true) => instrument.hyperliquid_spot_archive(),
            (3, false) => instrument.base(),
            _ => instrument.symbol(),
        }
    }
    fn name(self) -> &'static str {
        match self.kind {
            Kind::Trades => "trades",
            Kind::Oi => "open_interest",
            Kind::Funding => "mark_price",
            Kind::Liquidations => "liquidations",
        }
    }
    fn unit(self, okx_contract_base: f64) -> f64 {
        if self.venue == 2 && !self.spot {
            okx_contract_base
        } else {
            1.0
        }
    }
}
fn sources() -> Vec<Source> {
    let mut result = Vec::new();
    for venue in 0..4 {
        for spot in [false, true] {
            result.push(Source {
                venue,
                spot,
                kind: Kind::Trades,
            });
        }
        for kind in [Kind::Oi, Kind::Funding] {
            result.push(Source {
                venue,
                spot: false,
                kind,
            });
        }
        if venue < 3 {
            result.push(Source {
                venue,
                spot: false,
                kind: Kind::Liquidations,
            });
        }
    }
    result
}

fn source_start(now: u64, kind: Kind) -> u64 {
    let window = if kind == Kind::Trades {
        TRADE_BACKFILL_WINDOW
    } else {
        BACKFILL_WINDOW
    };
    now.saturating_sub(window) / HOUR * HOUR
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Timed {
    time: u64,
    value: f64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Funding {
    time: u64,
    rate: f64,
    next: u64,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Minute {
    #[serde(default)]
    premium_samples: BTreeMap<u8, crate::domain::premium::PremiumObservation>,
    #[serde(default)]
    oi_samples: BTreeMap<u8, Timed>,
    #[serde(default)]
    premium: Option<crate::domain::premium::PremiumObservation>,
    #[serde(default)]
    trade_count: Option<u64>,
    #[serde(default)]
    candle: Option<Candle>,
    delta: f64,
    volume: f64,
    price: Option<Timed>,
    oi: Option<Timed>,
    funding: Option<Funding>,
    #[serde(default)]
    price_range: Option<[f64; 2]>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Liquidation {
    time: u64,
    price: f64,
    quantity: f64,
    long: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileSummary {
    version: u8,
    hour: u64,
    source: usize,
    unit: f64,
    minutes: BTreeMap<u64, Minute>,
    liquidations: Vec<Liquidation>,
    /// Empty trade files do not certify that a feed was connected and observed zero trades.
    observations: usize,
}

async fn publish(
    ctx: &MarketContext,
    files: &BTreeMap<(u64, usize), FileSummary>,
    start: u64,
    end: u64,
) {
    let mut by_time: BTreeMap<_, _> = ctx
        .buffer
        .lock()
        .await
        .get_all_data()
        .into_iter()
        .map(|row| (row.candle_open_time, row))
        .collect();
    // An initial price-bootstrap outage must not leave a healthy backfill worker with no
    // rows to enrich. The independently fetched official Binance minute candles can fill it.
    for file in files.values().filter(|file| file.source == 0) {
        for (&time, minute) in &file.minutes {
            if let Some(candle) = &minute.candle {
                by_time.entry(time / 1_000).or_insert_with(|| TotalData {
                    candle_open_time: time / 1_000,
                    current_time: time + MINUTE - 1,
                    candle: candle.clone(),
                    open_interest: 0.0,
                    open_interest_ohlc: None,
                    trade_delta: None,
                    cumulative_perp_volume_delta: 0.0,
                    cumulative_spot_volume_delta: 0.0,
                    derivatives: Default::default(),
                    provenance: DataProvenance {
                        candle: MetricSource::FuturesKline,
                        ..Default::default()
                    },
                });
            }
        }
    }
    let rows: Vec<_> = by_time.into_values().collect();
    let (enriched, moments) = reconstruct(&rows, files, start, end);
    let count = enriched.iter().filter(|r| r.trade_delta.is_some()).count();
    let (published_cvd_minutes, missing_cvd_minutes) = {
        let mut buffer = ctx.buffer.lock().await;
        buffer.merge_archive(enriched);
        buffer
            .get_all_data()
            .into_iter()
            .filter(|row| (start..end).contains(&(row.candle_open_time * 1_000)))
            .fold((0usize, 0usize), |(available, missing), row| {
                if row.trade_delta.is_some() {
                    (available + 1, missing)
                } else {
                    (available, missing + 1)
                }
            })
    };
    let now = Utc::now().timestamp_millis() as u64;
    let profile = {
        let mut profile = ctx.open_interest_profile.lock().await;
        profile.replace_historical_minutes(&moments, now);
        profile.snapshot()
    };
    if let Ok(message) =
        (crate::api::protocol::WebSocketMessage::OpenInterestProfileUpdate { profile }).to_json()
    {
        let _ = ctx.live_tx.send(message);
    }
    if let Err(error) = broadcast_historical_snapshot(ctx).await {
        tracing::warn!(%error, "cannot publish indicator backfill");
    }
    metrics::gauge!("indicator_backfill_cvd_minutes", "symbol" => ctx.binance.symbol.clone())
        .set(count as f64);
    metrics::gauge!("indicator_backfill_cached_files", "symbol" => ctx.binance.symbol.clone())
        .set(files.len() as f64);
    metrics::gauge!("indicator_backfill_published_cvd_minutes", "symbol" => ctx.binance.symbol.clone()).set(published_cvd_minutes as f64);
    metrics::gauge!("indicator_backfill_missing_cvd_minutes", "symbol" => ctx.binance.symbol.clone()).set(missing_cvd_minutes as f64);
    ctx.health.update_component_with_metrics(
        "indicator_backfill",
        crate::health::HealthStatus::Degraded,
        Some("backfill running; available history published".into()),
        Some(serde_json::json!({
            "cached_files": files.len(),
            "reconstructed_cvd_minutes": count,
            "published_cvd_minutes": published_cvd_minutes,
            "missing_cvd_minutes": missing_cvd_minutes,
            "range_start_ms": start,
            "range_end_ms": end,
        })),
    );
}

pub(crate) async fn run(ctx: Arc<MarketContext>, scheduler: HistoryScheduler) {
    let pass = scheduler.begin(ctx.binance.instrument());
    tracing::debug!(event = "history.waiting", symbol = %ctx.binance.symbol, "chart backfill waiting for selection");
    if ctx.daily_reconciliation_settings.indicator_backfill_enabled {
        ctx.health.update_component(
            "indicator_backfill",
            crate::health::HealthStatus::Degraded,
            Some("history paused until this chart is selected".into()),
        );
    }
    let mut shutdown = ctx.shutdown_rx.clone();
    if *shutdown.borrow() {
        return;
    }
    tokio::select! {
        _ = shutdown.changed() => {},
        _ = async {
            crate::history::bootstrap::fetch_remote(ctx.clone(), &pass).await;
            if ctx.daily_reconciliation_settings.indicator_backfill_enabled {
                worker(ctx, pass).await;
            }
        } => {},
    }
}

fn complete_local_hours(rows: &[TotalData]) -> BTreeMap<u64, usize> {
    let mut local_hours = BTreeMap::<u64, usize>::new();
    for row in rows {
        if matches!(
            row.provenance.candle,
            MetricSource::LiveStream | MetricSource::PersistedLive
        ) && row.trade_delta.is_some_and(|d| {
            d.complete
                && d.trade_count.is_some()
                && d.perp_volume.is_some()
                && d.spot_volume.is_some()
        }) && row.provenance.open_interest.is_available()
            && row.derivatives.premium_index.is_some()
            && row.derivatives.premium_samples > 0
            && row.derivatives.liquidations.is_some()
        {
            *local_hours
                .entry(row.candle_open_time * 1_000 / HOUR * HOUR)
                .or_default() += 1;
        }
    }
    local_hours
}

// Pause only the failing feed for this pass. A missing file (HTTP 404) is a
// successful provider response and must not prevent checking older hours.
struct SourceFailures(Vec<u8>);

impl SourceFailures {
    fn new(count: usize) -> Self {
        Self(vec![0; count])
    }

    fn can_attempt(&self, source: usize) -> bool {
        self.0[source] < 8
    }

    fn record(&mut self, source: usize, success: bool) {
        self.0[source] = if success {
            0
        } else {
            self.0[source].saturating_add(1)
        };
    }
}

async fn worker(ctx: Arc<MarketContext>, pass: HistoryPass) {
    let directory = ctx
        .storage
        .lock()
        .await
        .data_dir()
        .join("indicator-backfill-v1");
    if let Err(error) = std::fs::create_dir_all(&directory) {
        tracing::warn!(%error, "cannot create indicator archive cache");
        return;
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
    {
        Ok(c) => c,
        Err(error) => {
            tracing::warn!(%error, "cannot create archive HTTP client");
            return;
        }
    };
    let mut files = BTreeMap::new();
    loop {
        let slot = pass.acquire().await;
        let now = Utc::now().timestamp_millis() as u64;
        let unit = match contract_size(ctx.binance.instrument(), &client).await {
            Ok(size) => size,
            Err(error) => {
                let cache_directory = directory.clone();
                let cached = tokio::task::spawn_blocking(move || {
                    cached_contract_size(&cache_directory, now)
                })
                .await
                .ok()
                .flatten();
                if let Some(size) = cached {
                    tracing::warn!(%error, "using previously verified cached OKX contract units");
                    size
                } else {
                    tracing::warn!(%error, "indicator backfill waiting for verified OKX units");
                    drop(slot);
                    tokio::time::sleep(Duration::from_secs(300)).await;
                    continue;
                }
            }
        };
        let start = source_start(now, Kind::Trades);
        let end = now.saturating_sub(15 * MINUTE) / HOUR * HOUR;
        files.retain(|(hour, _), _| *hour >= start);
        let cache_directory = directory.clone();
        let existing = files.keys().copied().collect();
        match tokio::task::spawn_blocking(move || {
            cache::read_available(&cache_directory, start, end, unit, &existing)
        })
        .await
        {
            Ok(cached) => files.extend(cached),
            Err(error) => tracing::warn!(%error, "archive cache scan failed"),
        }
        let sources = sources();
        files.retain(|(hour, index), _| *hour >= source_start(now, sources[*index].kind));
        publish(&ctx, &files, start, end).await;
        let local_hours = complete_local_hours(&ctx.buffer.lock().await.get_all_data());
        tracing::info!(
            event = "history.started", symbol = %ctx.binance.symbol,
            cached_files = files.len(),
            "chart backfill started; live collection continues"
        );
        let mut failures = SourceFailures::new(sources.len());
        let mut failed_requests = 0;
        let mut missing_archives = 0;
        drop(slot);
        for offset in (0..((end - start) / HOUR)).rev() {
            let hour = start + offset * HOUR;
            let mut changed = false;
            for (index, spec) in sources.iter().enumerate() {
                if hour < source_start(now, spec.kind) {
                    continue;
                }
                // The profile is not persisted at tick resolution, so even complete local
                // minutes still need historical perp prices/OI for its sampled reconstruction.
                if local_hours.get(&hour) == Some(&60)
                    && (spec.spot || spec.kind == Kind::Liquidations)
                {
                    continue;
                }
                if files.contains_key(&(hour, index)) || !failures.can_attempt(index) {
                    continue;
                }
                let _slot = pass.acquire().await;
                match download(&client, index, hour, spec.unit(unit), &ctx.binance).await {
                    Ok(Some(summary)) => {
                        failures.record(index, true);
                        let path = cache_path(&directory, hour, index);
                        let saved = tokio::task::spawn_blocking(move || {
                            let result = save_cache(&path, &summary);
                            (summary, result)
                        })
                        .await;
                        let (summary, result) = match saved {
                            Ok(saved) => saved,
                            Err(error) => {
                                tracing::warn!(%error, "archive cache writer failed");
                                continue;
                            }
                        };
                        match result {
                            Ok(()) => ctx.health.update_component(
                                "archive_cache",
                                crate::health::HealthStatus::Healthy,
                                None,
                            ),
                            Err(error) => {
                                tracing::warn!(%error, "cannot persist archive summary");
                                ctx.health.update_component(
                                    "archive_cache",
                                    crate::health::HealthStatus::Unhealthy,
                                    Some(error),
                                );
                            }
                        }
                        files.insert((hour, index), summary);
                        changed = true;
                    }
                    Ok(None) => {
                        failures.record(index, true);
                        missing_archives += 1;
                        metrics::counter!("indicator_backfill_missing_archives_total", "symbol" => ctx.binance.symbol.clone(), "source" => spec.exchange(), "kind" => spec.name()).increment(1);
                        tracing::debug!(
                            symbol = %ctx.binance.symbol,
                            hour,
                            source = spec.exchange(),
                            kind = spec.name(),
                            "archive not published; leaving a gap for a later pass"
                        );
                    }
                    Err(error) => {
                        failures.record(index, false);
                        failed_requests += 1;
                        metrics::counter!("indicator_backfill_failures_total", "symbol" => ctx.binance.symbol.clone(), "source" => spec.exchange(), "kind" => spec.name()).increment(1);
                        tracing::warn!(symbol = %ctx.binance.symbol, %error, hour, source = spec.exchange(), kind = spec.name(), "archive download failed or data rejected; leaving a gap");
                        if !failures.can_attempt(index) {
                            tracing::warn!(source = spec.exchange(), kind = spec.name(), "pausing failed archive feed until next pass; other feeds will continue");
                        }
                    }
                }
            }
            if changed {
                let _slot = pass.acquire().await;
                publish(&ctx, &files, start, end).await;
                tracing::debug!(
                    event = "history.progress", symbol = %ctx.binance.symbol,
                    hour_start_ms = hour,
                    cached_files = files.len(),
                    "available indicator backfill files loaded for hour"
                );
            }
        }
        tracing::info!(event = "history.pass_completed", symbol = %ctx.binance.symbol, cached_files = files.len(), missing_archives, failed_requests, retry_secs = 900, "chart backfill pass completed");
        let complete = failed_requests == 0 && missing_archives == 0;
        ctx.health.update_component_with_metrics("indicator_backfill",
            if complete { crate::health::HealthStatus::Healthy } else { crate::health::HealthStatus::Degraded },
            Some(if complete { "archive pass complete; available history published" } else { "some archives missing, failed or rejected; retry scheduled" }.into()),
            Some(serde_json::json!({"cached_files": files.len(), "missing_archives": missing_archives, "failed_requests": failed_requests, "range_start_ms": start, "range_end_ms": end})),
        );
        tokio::time::sleep(Duration::from_secs(15 * 60)).await;
    }
}
