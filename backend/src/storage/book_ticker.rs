use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Days, Utc};
use crossbeam_channel::{bounded, Sender};
use metrics::{counter, gauge};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::error::{Result, TradingError};
use crate::storage::StorageSettings;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum BookTickerMarket {
    Spot,
    Futures,
}

impl BookTickerMarket {
    fn as_str(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Futures => "futures",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookTickerSnapshot {
    pub timestamp_ms: u64,
    pub bid: f64,
    pub ask: f64,
    pub market: BookTickerMarket,
}

impl BookTickerSnapshot {
    #[must_use]
    pub const fn new(timestamp_ms: u64, bid: f64, ask: f64, market: BookTickerMarket) -> Self {
        Self {
            timestamp_ms,
            bid,
            ask,
            market,
        }
    }
}

#[derive(Debug, Default)]
pub struct BookTickerStats {
    pub total_snapshots: AtomicU64,
    pub total_bytes_written: AtomicU64,
    pub total_write_errors: AtomicU64,
    pub total_dropped: AtomicU64,
    pub current_queue_depth: AtomicUsize,
}

enum WriterMessage {
    Snapshot(BookTickerSnapshot),
    Flush,
    Shutdown,
}

pub struct BookTickerStorage {
    data_dir: PathBuf,
    writer_handle: Option<std::thread::JoinHandle<()>>,
    writer_tx: Option<Sender<WriterMessage>>,
    stats: Arc<BookTickerStats>,
    last_error: Arc<RwLock<Option<String>>>,
}

impl BookTickerStorage {
    pub fn new(base_dir: impl AsRef<Path>, settings: StorageSettings) -> Result<Self> {
        if settings.buffer_size == 0 {
            return Err(TradingError::ConfigError(
                "storage.buffer_size must be greater than 0".to_string(),
            ));
        }
        if settings.flush_interval_secs == 0 {
            return Err(TradingError::ConfigError(
                "storage.flush_interval_secs must be greater than 0".to_string(),
            ));
        }

        let data_dir = base_dir.as_ref().join("book_ticker");
        fs::create_dir_all(&data_dir).map_err(TradingError::StorageError)?;

        let stats = Arc::new(BookTickerStats::default());
        let last_error = Arc::new(RwLock::new(None));
        let (tx, rx) = bounded::<WriterMessage>(settings.buffer_size);

        let writer_stats = stats.clone();
        let writer_dir = data_dir.clone();
        let writer_last_error = last_error.clone();
        let writer_settings = settings.clone();

        let writer_handle = std::thread::spawn(move || {
            let mut last_flush = Instant::now();
            let mut file_cache = None;
            let mut pending = Vec::with_capacity(writer_settings.buffer_size);
            let ticker = crossbeam_channel::tick(Duration::from_secs(
                writer_settings.flush_interval_secs,
            ));

            loop {
                crossbeam_channel::select! {
                    recv(rx) -> msg => {
                        match msg {
                            Ok(WriterMessage::Snapshot(snapshot)) => {
                                pending.push(snapshot);
                                let pending_size = pending.len().saturating_add(rx.len());
                                writer_stats.current_queue_depth.store(pending_size, Ordering::Relaxed);
                                gauge!("book_ticker_queue_depth").set(pending_size as f64);

                                if pending.len() >= writer_settings.buffer_size {
                                    if let Err(err) = Self::flush_pending(
                                        &mut pending,
                                        &writer_dir,
                                        &writer_stats,
                                        &mut file_cache,
                                        writer_settings.fsync_on_flush,
                                    ) {
                                        Self::record_write_error(&writer_stats, &writer_last_error, &err);
                                    }
                                    let pending_size = pending.len().saturating_add(rx.len());
                                    writer_stats.current_queue_depth.store(pending_size, Ordering::Relaxed);
                                    gauge!("book_ticker_queue_depth").set(pending_size as f64);
                                    last_flush = Instant::now();
                                }
                            }
                            Ok(WriterMessage::Flush) => {
                                if let Err(err) = Self::flush_pending(
                                    &mut pending,
                                    &writer_dir,
                                    &writer_stats,
                                    &mut file_cache,
                                    writer_settings.fsync_on_flush,
                                ) {
                                    Self::record_write_error(&writer_stats, &writer_last_error, &err);
                                }
                                let pending_size = pending.len().saturating_add(rx.len());
                                writer_stats.current_queue_depth.store(pending_size, Ordering::Relaxed);
                                gauge!("book_ticker_queue_depth").set(pending_size as f64);
                                last_flush = Instant::now();
                            }
                            Ok(WriterMessage::Shutdown) => {
                                if let Err(err) = Self::flush_pending(
                                    &mut pending,
                                    &writer_dir,
                                    &writer_stats,
                                    &mut file_cache,
                                    writer_settings.fsync_on_flush,
                                ) {
                                    Self::record_write_error(&writer_stats, &writer_last_error, &err);
                                }
                                let pending_size = pending.len().saturating_add(rx.len());
                                writer_stats.current_queue_depth.store(pending_size, Ordering::Relaxed);
                                gauge!("book_ticker_queue_depth").set(pending_size as f64);
                                break;
                            }
                            Err(_) => {
                                if let Err(err) = Self::flush_pending(
                                    &mut pending,
                                    &writer_dir,
                                    &writer_stats,
                                    &mut file_cache,
                                    writer_settings.fsync_on_flush,
                                ) {
                                    Self::record_write_error(&writer_stats, &writer_last_error, &err);
                                }
                                let pending_size = pending.len().saturating_add(rx.len());
                                writer_stats.current_queue_depth.store(pending_size, Ordering::Relaxed);
                                gauge!("book_ticker_queue_depth").set(pending_size as f64);
                                break;
                            }
                        }
                    }
                    recv(ticker) -> _ => {
                        if !pending.is_empty()
                            && last_flush.elapsed().as_secs() >= writer_settings.flush_interval_secs
                        {
                            if let Err(err) = Self::flush_pending(
                                &mut pending,
                                &writer_dir,
                                &writer_stats,
                                &mut file_cache,
                                writer_settings.fsync_on_flush,
                            ) {
                                Self::record_write_error(&writer_stats, &writer_last_error, &err);
                            }
                            last_flush = Instant::now();
                        }
                    }
                }
            }
        });

        Ok(Self {
            data_dir,
            writer_handle: Some(writer_handle),
            writer_tx: Some(tx),
            stats,
            last_error,
        })
    }

    #[allow(dead_code)]
    pub fn stats(&self) -> Arc<BookTickerStats> {
        self.stats.clone()
    }

    #[allow(dead_code)]
    pub fn last_error(&self) -> Option<String> {
        self.last_error.read().clone()
    }

    pub fn store_snapshot(&self, snapshot: BookTickerSnapshot) -> Result<()> {
        let Some(ref tx) = self.writer_tx else {
            return Err(TradingError::SystemError(
                "Book ticker writer not available".to_string(),
            ));
        };

        match tx.try_send(WriterMessage::Snapshot(snapshot)) {
            Ok(()) => {
                let _ = self.stats.total_snapshots.fetch_add(1, Ordering::Relaxed);
                let depth = tx.len();
                self.stats
                    .current_queue_depth
                    .store(depth, Ordering::Relaxed);
                gauge!("book_ticker_queue_depth").set(depth as f64);
                counter!("book_ticker_snapshots_total").increment(1);
                Ok(())
            }
            Err(crossbeam_channel::TrySendError::Full(_)) => {
                let _ = self.stats.total_dropped.fetch_add(1, Ordering::Relaxed);
                counter!("book_ticker_queue_drops_total").increment(1);
                Err(TradingError::BufferOverflow)
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => Err(
                TradingError::SystemError("Book ticker writer disconnected".to_string()),
            ),
        }
    }

    #[allow(dead_code)]
    pub fn flush(&self) -> Result<()> {
        if let Some(ref tx) = self.writer_tx {
            tx.send(WriterMessage::Flush).map_err(|_| {
                TradingError::SystemError(
                    "Failed to send flush command to book ticker writer".to_string(),
                )
            })?;
        }
        Ok(())
    }

    pub fn load_range(
        &self,
        market: BookTickerMarket,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<Vec<BookTickerSnapshot>> {
        if start_ms > end_ms {
            return Ok(Vec::new());
        }

        let start_dt = DateTime::<Utc>::from_timestamp_millis(start_ms as i64)
            .unwrap_or_else(|| Utc::now());
        let end_dt = DateTime::<Utc>::from_timestamp_millis(end_ms as i64)
            .unwrap_or_else(|| Utc::now());
        let mut date = start_dt.date_naive();
        let end_date = end_dt.date_naive();

        let mut snapshots = Vec::new();
        while date <= end_date {
            let date_str = date.format("%Y-%m-%d").to_string();
            let dir = self.data_dir.join(&date_str);
            if dir.exists() {
                let mut files = Vec::new();
                if let Ok(entries) = fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.extension().and_then(|s| s.to_str()) == Some("jsonl")
                            && path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .map(|name| name.contains(market.as_str()))
                                .unwrap_or(false)
                        {
                            files.push(path);
                        }
                    }
                }
                files.sort();
                for path in files {
                    let file = File::open(&path).map_err(TradingError::StorageError)?;
                    let reader = BufReader::new(file);
                    for line in reader.lines().flatten() {
                        let snapshot: BookTickerSnapshot =
                            serde_json::from_str(&line).map_err(|e| {
                                TradingError::StorageError(std::io::Error::new(
                                    std::io::ErrorKind::InvalidData,
                                    e.to_string(),
                                ))
                            })?;
                        if snapshot.market != market {
                            continue;
                        }
                        if snapshot.timestamp_ms < start_ms {
                            continue;
                        }
                        if snapshot.timestamp_ms > end_ms {
                            continue;
                        }
                        snapshots.push(snapshot);
                    }
                }
            }
            date = date
                .checked_add_days(Days::new(1))
                .unwrap_or(date.succ_opt().unwrap_or(date));
        }

        snapshots.sort_by_key(|snapshot| snapshot.timestamp_ms);
        Ok(snapshots)
    }

    #[allow(dead_code)]
    pub fn load_latest_before(
        &self,
        market: BookTickerMarket,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<Option<BookTickerSnapshot>> {
        let mut snapshots = self.load_range(market, start_ms, end_ms)?;
        Ok(snapshots.pop())
    }

    fn flush_pending(
        pending: &mut Vec<BookTickerSnapshot>,
        data_dir: &Path,
        stats: &BookTickerStats,
        file_cache: &mut Option<(PathBuf, File)>,
        fsync_on_flush: bool,
    ) -> Result<()> {
        if pending.is_empty() {
            return Ok(());
        }

        let snapshots = std::mem::take(pending);
        let mut bytes_written = 0u64;

        for snapshot in snapshots {
            let file_path = Self::file_path(data_dir, snapshot.timestamp_ms, snapshot.market);
            let file = match file_cache {
                Some((path, file)) if path == &file_path => file,
                _ => {
                    if let Some((_, mut file)) = file_cache.take() {
                        let _ = file.flush();
                        if fsync_on_flush {
                            let _ = file.sync_all();
                        }
                    }
                    let file = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&file_path)
                        .map_err(TradingError::StorageError)?;
                    *file_cache = Some((file_path.clone(), file));
                    &mut file_cache.as_mut().unwrap().1
                }
            };

            let json = serde_json::to_string(&snapshot).map_err(|e| {
                TradingError::StorageError(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    e.to_string(),
                ))
            })?;
            writeln!(file, "{}", json).map_err(TradingError::StorageError)?;
            bytes_written = bytes_written.saturating_add(json.len() as u64 + 1);
        }

        if let Some((_, file)) = file_cache.as_mut() {
            if let Err(err) = file.flush() {
                return Err(TradingError::StorageError(err));
            }
            if fsync_on_flush {
                if let Err(err) = file.sync_all() {
                    return Err(TradingError::StorageError(err));
                }
            }
        }

        let _ = stats
            .total_bytes_written
            .fetch_add(bytes_written, Ordering::Relaxed);

        Ok(())
    }

    fn file_path(data_dir: &Path, timestamp_ms: u64, market: BookTickerMarket) -> PathBuf {
        let dt = DateTime::<Utc>::from_timestamp_millis(timestamp_ms as i64)
            .unwrap_or_else(|| Utc::now());
        let date = dt.format("%Y-%m-%d").to_string();
        let hour = dt.format("%H").to_string();
        let dir = data_dir.join(&date);
        let _ = fs::create_dir_all(&dir);
        dir.join(format!("book_ticker_{}_{}.jsonl", market.as_str(), hour))
    }

    fn record_write_error(
        stats: &BookTickerStats,
        last_error: &Arc<RwLock<Option<String>>>,
        err: &TradingError,
    ) {
        let _ = stats.total_write_errors.fetch_add(1, Ordering::Relaxed);
        let mut guard = last_error.write();
        *guard = Some(err.to_string());
    }
}

impl Drop for BookTickerStorage {
    fn drop(&mut self) {
        if let Some(tx) = self.writer_tx.take() {
            let _ = tx.send(WriterMessage::Shutdown);
        }
        if let Some(handle) = self.writer_handle.take() {
            let _ = handle.join();
        }
    }
}
