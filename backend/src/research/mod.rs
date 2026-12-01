//! Durable event inputs and point-in-time minute revisions, separate from display caches.
use crate::{
    domain::TotalData,
    storage::journal::{self, Event, Journal, Record},
};
pub mod replay;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

pub const DATASET_SCHEMA: u16 = 2;
pub const FEATURE_SCHEMA: u16 = 2;
#[derive(Clone)]
pub struct Research {
    pub features: crate::features::FeatureHub,
    commit_order: std::sync::Arc<tokio::sync::Mutex<()>>,
    pub events: Journal,
    pub minutes: Journal,
    pub query_slots: std::sync::Arc<tokio::sync::Semaphore>,
    pub publication: std::sync::Arc<tokio::sync::Mutex<()>>,
}
impl Research {
    pub fn open(root: &Path, symbol: &str) -> Result<Self, String> {
        Ok(Self {
            features: crate::features::FeatureHub::new(symbol),
            commit_order: Default::default(),
            events: Journal::open(root.join("research/six-venues/events"), symbol)?,
            minutes: Journal::open(root.join("research/six-venues/minutes"), symbol)?,
            query_slots: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            publication: Default::default(),
        })
    }
    pub async fn commit(&self, rows: Vec<TotalData>, reason: &str) -> Result<u64, String> {
        let _order = self.commit_order.lock().await;
        let through = self.events.flush().await?;
        let feature_rows = rows.clone();
        let sequence = self
            .minutes
            .append_committed(
                Event::Minutes {
                    rows,
                    raw_committed_through: through,
                    reason: reason.into(),
                    feed_health: Some(self.events.committed_head().feed_health),
                },
                crate::domain::time::current_unix_time(),
            )
            .await?;
        self.features
            .commit(feature_rows, self.minutes.committed_head());
        Ok(sequence)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u16,
    pub feature_schema_version: u16,
    pub symbol: String,
    pub feature_artifact_sha256: String,
    pub as_of_ms: u64,
    pub available_through_ms: u64,
    pub through_sequence: u64,
    pub journal_hash: String,
    pub rows: Vec<TotalData>,
    pub feed_health: Vec<journal::FeedEvidence>,
}
/// Replay knowledge order, never exchange-time order. Later corrections cannot enter an earlier query.
pub fn as_of(
    directory: &Path,
    symbol: &str,
    at_ms: u64,
    through_sequence: u64,
) -> Result<Snapshot, String> {
    as_of_range(directory, symbol, at_ms, through_sequence, 0, u64::MAX)
}
pub fn as_of_range(
    directory: &Path,
    symbol: &str,
    at_ms: u64,
    through_sequence: u64,
    from_secs: u64,
    to_secs: u64,
) -> Result<Snapshot, String> {
    let mut rows = BTreeMap::new();
    let mut feed_health = Vec::new();
    let mut pending = BTreeMap::new();
    let mut pending_feeds = None;
    let (mut last, mut checksum, mut available) = (0, String::new(), 0);
    journal::visit_range(directory, symbol, at_ms, 0, through_sequence, |record| {
        if record.sequence > through_sequence {
            return Ok(());
        }
        let durable = record.durable_at_ms.ok_or("missing durable availability")?;
        match record.event {
            Event::Minutes {
                rows: updates,
                feed_health: feeds,
                ..
            } => {
                pending_feeds = Some(feeds.unwrap_or_default());
                for row in updates {
                    if (from_secs..to_secs).contains(&row.candle_open_time_secs) {
                        pending.insert(row.candle_open_time_secs, row);
                    }
                }
            }
            Event::Commit { .. } => {
                last = record.sequence;
                checksum = record.checksum;
                available = durable;
                if let Some(feeds) = pending_feeds.take() {
                    feed_health = feeds
                        .into_iter()
                        .filter(journal::FeedEvidence::active)
                        .collect();
                }
                rows.append(&mut pending);
            }
            _ => return Err("unexpected event in minute journal".into()),
        }
        Ok(())
    })?;
    Ok(Snapshot {
        schema_version: DATASET_SCHEMA,
        feature_schema_version: FEATURE_SCHEMA,
        symbol: symbol.into(),
        feature_artifact_sha256: feature_hash(),
        as_of_ms: at_ms,
        through_sequence: last,
        journal_hash: checksum,
        available_through_ms: available,
        rows: rows
            .into_values()
            .map(|mut row| {
                row.clear_legacy_aggregates();
                row
            })
            .collect(),
        feed_health,
    })
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u16,
    pub symbol: String,
    pub as_of_ms: u64,
    pub through_sequence: u64,
    pub journal_hash: String,
    pub content_sha256: String,
    pub rows: usize,
    pub backend_version: String,
    pub feature_artifact_sha256: String,
    pub feature_schema_version: u16,
}
/// Content-addressed immutable exports: existing bytes must match, never overwrite a version.
pub fn export(snapshot: &Snapshot, output: &Path) -> Result<PathBuf, String> {
    if snapshot.feature_artifact_sha256 != feature_hash() {
        return Err("snapshot requires a different feature artifact".into());
    }
    let bytes = serde_json::to_vec(snapshot).map_err(|e| e.to_string())?;
    let digest = journal::hash(&bytes);
    let directory = output.join(&digest);
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    immutable_file(&directory.join("snapshot.json"), &bytes)?;
    let manifest = Manifest {
        schema_version: DATASET_SCHEMA,
        symbol: snapshot.symbol.clone(),
        as_of_ms: snapshot.as_of_ms,
        through_sequence: snapshot.through_sequence,
        journal_hash: snapshot.journal_hash.clone(),
        content_sha256: digest,
        rows: snapshot.rows.len(),
        backend_version: env!("CARGO_PKG_VERSION").into(),
        feature_artifact_sha256: feature_hash(),
        feature_schema_version: FEATURE_SCHEMA,
    };
    immutable_file(
        &directory.join("manifest.json"),
        &serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )?;
    let feature_directory = directory.join("features");
    std::fs::create_dir_all(&feature_directory).map_err(|e| e.to_string())?;
    for (name, bytes) in feature_sources() {
        immutable_file(&feature_directory.join(name), bytes)?;
    }
    std::fs::File::open(&feature_directory)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    std::fs::File::open(&directory)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(directory)
}
pub(crate) fn immutable_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    static TEMPORARY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = TEMPORARY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = path.with_extension(format!(
        "{}-{}-{unique}.tmp",
        std::process::id(),
        crate::domain::time::current_unix_time()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        match std::fs::hard_link(&temporary, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::read(path).map_err(|e| e.to_string())? != bytes {
                    return Err("immutable dataset content mismatch".into());
                }
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    })();
    let _ = std::fs::remove_file(temporary);
    result
}

pub async fn record(ctx: &crate::app::market::MarketContext, event: Event, received: u64) -> bool {
    match ctx.state.research.events.enqueue(event, received).await {
        Ok(()) => true,
        Err(error) => {
            fail(ctx, &error);
            false
        }
    }
}
pub async fn commit(
    ctx: &crate::app::market::MarketContext,
    rows: &[TotalData],
    reason: &str,
) -> Option<u64> {
    if rows.is_empty() {
        return Some(ctx.state.research.minutes.committed_sequence());
    }
    match ctx.state.research.commit(rows.to_vec(), reason).await {
        Ok(sequence) => {
            ctx.health.update_component(
                "research_journal",
                crate::health::HealthStatus::Healthy,
                None,
            );
            Some(sequence)
        }
        Err(error) => {
            fail(ctx, &error);
            None
        }
    }
}
fn fail(ctx: &crate::app::market::MarketContext, error: &str) {
    ctx.health.update_component(
        "research_journal",
        crate::health::HealthStatus::Unhealthy,
        Some(error.into()),
    );
    ctx.session.tasks.fail();
}

pub fn records(
    directory: &Path,
    symbol: &str,
    after: u64,
    through: u64,
    limit: usize,
) -> Result<Vec<Record>, String> {
    let mut result = Vec::new();
    journal::visit_range(
        directory,
        symbol,
        u64::MAX,
        after,
        through.min(after.saturating_add(limit as u64)),
        |record| {
            if record.sequence > after && record.sequence <= through && result.len() < limit {
                result.push(record);
            }
            Ok(())
        },
    )?;
    Ok(result)
}

/// Offline export obtains the writer lock: stop collection or use a restored backup.
pub fn cli(args: &[String]) -> Result<(), String> {
    if !(6..=7).contains(&args.len()) {
        return Err(
            "usage: backend dataset MARKET_DATA_ROOT SYMBOL AS_OF_MS FROM_MS TO_MS OUTPUT [THROUGH_SEQUENCE]".into(),
        );
    }
    let at = args[2].parse::<u64>().map_err(|e| e.to_string())?;
    let from = args[3].parse::<u64>().map_err(|e| e.to_string())?;
    let to = args[4].parse::<u64>().map_err(|e| e.to_string())?;
    if to <= from || to - from > 31 * 86_400_000 {
        return Err("dataset range must be 1..31 days".into());
    }
    let journal = Journal::open(
        Path::new(&args[0]).join("research/six-venues/minutes"),
        &args[1],
    )?;
    let through = args
        .get(6)
        .map(|v| v.parse::<u64>().map_err(|e| e.to_string()))
        .transpose()?
        .unwrap_or(journal.committed_sequence());
    if through > journal.committed_sequence() {
        return Err("dataset cursor exceeds committed journal".into());
    }
    let snapshot = as_of_range(
        journal.directory(),
        &args[1],
        at,
        through,
        from.div_ceil(1000),
        to.div_ceil(1000),
    )?;
    println!("{}", export(&snapshot, Path::new(&args[5]))?.display());
    Ok(())
}

pub fn feature_hash() -> String {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        let bytes: Vec<_> = feature_sources()
            .iter()
            .flat_map(|(_, bytes)| bytes.iter().copied())
            .collect();
        journal::hash(&bytes)
    })
    .clone()
}
pub(crate) fn feature_sources() -> &'static [(&'static str, &'static [u8])] {
    &[
        (
            "index.js",
            include_bytes!("../../../packages/market-features/index.js"),
        ),
        (
            "hurst.js",
            include_bytes!("../../../packages/market-features/hurst.js"),
        ),
        (
            "rollingBands.js",
            include_bytes!("../../../packages/market-features/rollingBands.js"),
        ),
        (
            "rollingDistribution.js",
            include_bytes!("../../../packages/market-features/rollingDistribution.js"),
        ),
        (
            "rollingCvd.js",
            include_bytes!("../../../packages/market-features/rollingCvd.js"),
        ),
        (
            "openInterest.js",
            include_bytes!("../../../packages/market-features/openInterest.js"),
        ),
        (
            "timeframes.js",
            include_bytes!("../../../packages/market-features/timeframes.js"),
        ),
        (
            "protocol.js",
            include_bytes!("../../../packages/market-features/protocol.js"),
        ),
        (
            "timestamp.js",
            include_bytes!("../../../packages/market-features/timestamp.js"),
        ),
        (
            "cli.mjs",
            include_bytes!("../../../packages/market-features/cli.mjs"),
        ),
        (
            "contract.js",
            include_bytes!("../../../packages/market-features/contract.js"),
        ),
        (
            "incrementalChart.js",
            include_bytes!("../../../packages/market-features/incrementalChart.js"),
        ),
        (
            "chart.js",
            include_bytes!("../../../packages/market-features/chart.js"),
        ),
        (
            "usSessionRange.js",
            include_bytes!("../../../packages/market-features/usSessionRange.js"),
        ),
        (
            "worker.mjs",
            include_bytes!("../../../packages/market-features/worker.mjs"),
        ),
        (
            "wire.js",
            include_bytes!("../../../packages/market-features/wire.js"),
        ),
        (
            "window.js",
            include_bytes!("../../../packages/market-features/window.js"),
        ),
        (
            "eligibility.js",
            include_bytes!("../../../packages/market-features/eligibility.js"),
        ),
        (
            "package.json",
            include_bytes!("../../../packages/market-features/package.json"),
        ),
    ]
}

#[cfg(test)]
mod tests;
