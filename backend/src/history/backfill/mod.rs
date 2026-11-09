//! Bounded, resumable reconstruction of displayed indicators and hidden CVD warmup history.
//! Archive data never enters the live collectors or their cumulative trade counters.
use crate::domain::HistoricalMoment;
use crate::domain::Instrument;
use crate::history::scheduler::{HistoryPass, HistoryScheduler};

use crate::{
    api::protocol::{ChartMinute, HistoricalPayload},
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
mod official;
mod providers;
mod publication;
mod queue;
mod reconstruct;
use crate::exchanges::okx::contract_size;
use archive::decode;
use cache::{cache_path, cached_contract_size, save_cache};
#[cfg(test)]
use providers::download;
use publication::Publication;
#[cfg(test)]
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
const CACHE_VERSION: u8 = 6;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Trades,
    Oi,
    Funding,
    /// Reserved cache IDs 4, 9 and 14; never fetched or loaded.
    Retired,
}
#[derive(Clone, Copy, Debug)]
struct Source {
    venue: usize,
    spot: bool,
    kind: Kind,
}
impl Source {
    fn has_official_trades(self) -> bool {
        self.kind == Kind::Trades && matches!(self.venue, 1 | 2)
    }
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
            Kind::Retired => unreachable!("retired archive source"),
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
                kind: Kind::Retired,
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
struct FileSummary {
    version: u8,
    hour: u64,
    source: usize,
    unit: f64,
    minutes: BTreeMap<u64, Minute>,
    /// Empty trade files do not certify that a feed was connected and observed zero trades.
    observations: usize,
    /// Older caches remain usable, but their provider was not recorded.
    #[serde(default)]
    provider: Provider,
    #[serde(default)]
    validation: cache::Validation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Provider {
    #[default]
    Legacy,
    BinanceRest,
    BybitArchive,
    OkxArchive,
    CryptoHftData,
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
    let mut shutdown = ctx.session.shutdown_rx.clone();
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
                && d.finalized
                && d.coverage_mask == u8::MAX
                && d.trade_count.is_some()
                && d.perp_volume.is_some()
                && d.spot_volume.is_some()
        }) && row.provenance.open_interest.is_available()
            && row.funding.funding_rate.is_some()
        {
            *local_hours
                .entry(row.candle_open_time_secs * 1_000 / HOUR * HOUR)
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
        .state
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
    let mut publication = Publication::new();
    let mut queue = queue::WorkQueue::default();
    let mut provider = providers::Downloader::default();
    let mut unresolved = BTreeSet::new();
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
        let end = queue::end(now);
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
        publication.refresh(&ctx, &mut files, start..end).await;
        let local_hours = complete_local_hours(&ctx.state.buffer.lock().await.get_all_data());
        tracing::info!(
            event = "history.started", symbol = %ctx.binance.symbol,
            cached_files = files.len(),
            "chart backfill started; live collection continues"
        );
        let mut failures = SourceFailures::new(sources.len());
        let mut failed_requests = 0;
        let mut missing_archives = 0;
        drop(slot);
        for _ in 0..128 {
            // Recompute eligibility after every request; a new recoverable hour
            // preempts the older scan as soon as the in-flight request finishes.
            let now = Utc::now().timestamp_millis() as u64;
            let Some((hour, index)) = queue.next(now, &files, &local_hours) else {
                break;
            };
            queue.attempted(hour, index, now);
            let spec = sources[index];
            unresolved.insert((hour, index));
            let result = if spec.has_official_trades()
                && files.get(&(hour, index)).is_some_and(FileSummary::official)
            {
                provider
                    .preferred(
                        &client,
                        index,
                        hour,
                        spec.unit(unit),
                        &ctx.binance,
                        Some(&pass),
                    )
                    .await
                    .map(Some)
                    .ok_or_else(|| {
                        "official refresh unavailable; retaining previous cache".to_string()
                    })
            } else if failures.can_attempt(index) {
                provider
                    .download(
                        &client,
                        index,
                        hour,
                        spec.unit(unit),
                        &ctx.binance,
                        Some(&pass),
                    )
                    .await
            } else if spec.has_official_trades() {
                // An unavailable fallback must not hide older days that the
                // exchange itself can serve. Only the fallback stays paused.
                match provider
                    .preferred(
                        &client,
                        index,
                        hour,
                        spec.unit(unit),
                        &ctx.binance,
                        Some(&pass),
                    )
                    .await
                {
                    Some(file) => Ok(Some(file)),
                    None => continue,
                }
            } else {
                continue;
            };
            match result {
                Ok(Some(mut summary)) => {
                    let changed = match summary.revalidate(files.get(&(hour, index)), now) {
                        Ok(changed) => changed,
                        Err(error) => {
                            failed_requests += 1;
                            tracing::warn!(%error, hour, index, "cache refresh rejected; retaining previous inputs");
                            continue;
                        }
                    };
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
                    unresolved.remove(&(hour, index));
                    files.insert((hour, index), summary);
                    if changed {
                        publication.changed(hour);
                    }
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
                        tracing::warn!(source = spec.exchange(), kind = spec.name(), "pausing failed fallback until next pass; official trade days and other feeds will continue");
                    }
                }
            }
            if publication.due() {
                let _slot = pass.acquire().await;
                publication
                    .refresh(
                        &ctx,
                        &mut files,
                        source_start(now, Kind::Trades)..queue::end(now),
                    )
                    .await;
            }
        }
        let now = Utc::now().timestamp_millis() as u64;
        let start = source_start(now, Kind::Trades);
        let end = queue::end(now);
        if publication.pending() {
            let _slot = pass.acquire().await;
            publication.refresh(&ctx, &mut files, start..end).await;
        }
        tracing::info!(event = "history.pass_completed", symbol = %ctx.binance.symbol, cached_files = files.len(), missing_archives, failed_requests, retry_secs = 30, "chart backfill pass completed");
        unresolved.retain(|(hour, index)| *hour >= source_start(now, sources[*index].kind));
        let complete = unresolved.is_empty() && queue.next(now, &files, &local_hours).is_none();
        ctx.health.update_component_with_metrics("indicator_backfill",
            if complete { crate::health::HealthStatus::Healthy } else { crate::health::HealthStatus::Degraded },
            Some(if complete { "archive pass complete; available history published" } else { "some archives missing, failed or rejected; retry scheduled" }.into()),
            Some(serde_json::json!({"cached_files": files.len(), "missing_archives": missing_archives, "failed_requests": failed_requests, "range_start_ms": start, "range_end_ms": end})),
        );
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}
