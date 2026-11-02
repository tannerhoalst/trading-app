//! High-performance storage module with zero-copy serialization and memory-mapped I/O.
//!
//! This module implements Jane Street-tier storage patterns optimized for:
//! - Zero-copy deserialization using rkyv
//! - Memory-mapped files for fast random access
//! - Lock-free append-only writes

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use crossbeam_channel::{bounded, Sender};
use memmap2::{Mmap, MmapOptions};
use metrics::{counter, gauge};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::error::{Result, TradingError};
use crate::metrics::MetricsCollector;

/// Storage writer configuration.
#[derive(Debug, Clone)]
pub struct StorageSettings {
    pub buffer_size: usize,
    pub flush_interval_secs: u64,
    pub fsync_on_flush: bool,
}

/// Stored trade format optimized for space efficiency
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredTrade {
    /// Price in integer format (multiply by 10^decimals)
    pub price: u64,
    /// Quantity in integer format (multiply by 10^decimals)
    pub quantity: u64,
    /// Side indicator
    pub is_buyer_maker: bool,
    /// Unix timestamp in milliseconds
    pub timestamp: u64,
}

impl StoredTrade {
    /// Create new stored trade
    #[inline]
    #[must_use]
    pub const fn new(price: u64, quantity: u64, is_buyer_maker: bool, timestamp: u64) -> Self {
        Self {
            price,
            quantity,
            is_buyer_maker,
            timestamp,
        }
    }

    /// Get human-readable datetime
    #[inline]
    #[must_use]
    pub fn datetime(&self) -> String {
        DateTime::<Utc>::from_timestamp_millis(self.timestamp as i64)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| "invalid".to_string())
    }
}

/// Storage statistics
#[derive(Debug, Default)]
pub struct StorageStats {
    pub total_trades: AtomicU64,
    pub total_bytes_written: AtomicU64,
    pub total_flushes: AtomicU64,
    pub last_flush_time: AtomicU64,
    pub current_buffer_size: AtomicUsize,
    pub current_channel_depth: AtomicUsize,
    pub current_pending_size: AtomicUsize,
    pub max_outstanding_trades: AtomicUsize,
    pub queue_capacity: AtomicUsize,
    pub total_write_errors: AtomicU64,
    pub total_dropped_trades: AtomicU64,
}

impl StorageStats {}

/// Paginated trade query results.
#[derive(Debug)]
pub struct PaginatedTrades {
    pub trades: Vec<StoredTrade>,
    pub total_available: usize,
    pub total_complete: bool,
}

/// High-performance data storage with zero-copy optimization
pub struct DataStorage {
    /// Base directory for data files
    data_dir: PathBuf,
    /// Background writer thread handle
    writer_handle: Option<std::thread::JoinHandle<()>>,
    /// Channel to signal writer thread
    writer_tx: Option<Sender<WriterMessage>>,
    /// Storage statistics
    stats: Arc<StorageStats>,
    /// Metrics collector
    metrics: Option<Arc<MetricsCollector>>,
    /// Memory-mapped files cache
    mmap_cache: Arc<RwLock<lru::LruCache<PathBuf, Arc<Mmap>>>>,
    /// Last write error captured by the writer.
    last_error: Arc<RwLock<Option<String>>>,
}

/// Commands for the background writer thread.
enum WriterMessage {
    Trade(StoredTrade),
    Reconcile {
        day: NaiveDate,
        trades: Vec<StoredTrade>,
        reply: tokio::sync::oneshot::Sender<Result<usize>>,
    },
    Flush,
    Shutdown,
}

impl DataStorage {
    /// Create new storage instance with background writer
    pub fn new(data_dir: impl AsRef<Path>, settings: StorageSettings) -> Result<Self> {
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

        let data_dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&data_dir).map_err(TradingError::StorageError)?;

        let stats = Arc::new(StorageStats::default());
        stats
            .queue_capacity
            .store(settings.buffer_size, Ordering::Relaxed);
        gauge!("storage_queue_capacity").set(settings.buffer_size as f64);
        let existing_bytes = Self::dir_size_bytes(&data_dir);
        stats
            .total_bytes_written
            .store(existing_bytes, Ordering::Relaxed);
        let last_error = Arc::new(RwLock::new(None));
        let (tx, rx) = bounded::<WriterMessage>(settings.buffer_size);

        // Start background writer thread
        let writer_stats = stats.clone();
        let writer_dir = data_dir.clone();
        let writer_last_error = last_error.clone();
        let writer_settings = settings.clone();
        let mmap_cache = Arc::new(RwLock::new(lru::LruCache::new(
            std::num::NonZeroUsize::new(10).unwrap(),
        )));
        let writer_mmap_cache = mmap_cache.clone();

        let writer_handle = std::thread::spawn(move || {
            let mut last_flush = Instant::now();
            let mut file_cache = None;
            let mut pending = Vec::with_capacity(writer_settings.buffer_size);
            let ticker =
                crossbeam_channel::tick(Duration::from_secs(writer_settings.flush_interval_secs));

            loop {
                crossbeam_channel::select! {
                    recv(rx) -> msg => {
                        match msg {
                            Ok(WriterMessage::Trade(trade)) => {
                                pending.push(trade);
                                Self::update_queue_metrics(
                                    &writer_stats,
                                    pending.len(),
                                    rx.len(),
                                    writer_settings.buffer_size,
                                );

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
                                    Self::update_queue_metrics(
                                        &writer_stats,
                                        pending.len(),
                                        rx.len(),
                                        writer_settings.buffer_size,
                                    );
                                    last_flush = Instant::now();
                                }
                            }
                            Ok(WriterMessage::Reconcile { day, trades, reply }) => {
                                let result = Self::flush_pending(
                                    &mut pending, &writer_dir, &writer_stats, &mut file_cache,
                                    writer_settings.fsync_on_flush,
                                ).and_then(|()| {
                                    // Atomic replacement changes the inode: never append to an old handle.
                                    file_cache = None;
                                    super::reconciled::write_day(&writer_dir, day, trades)
                                });
                                // A failure can still have committed some hours. Invalidate those maps too.
                                writer_mmap_cache.write().clear();
                                let result = result.map(|(count, bytes)| {
                                    writer_stats.total_trades.fetch_add(count as u64, Ordering::Relaxed);
                                    writer_stats.total_bytes_written.fetch_add(bytes as u64, Ordering::Relaxed);
                                    writer_stats.total_flushes.fetch_add(1, Ordering::Relaxed);
                                    writer_stats.last_flush_time.store(Utc::now().timestamp_millis() as u64, Ordering::Relaxed);
                                    count
                                });
                                if let Err(error) = &result {
                                    Self::record_write_error(&writer_stats, &writer_last_error, error);
                                }
                                Self::update_queue_metrics(&writer_stats, pending.len(), rx.len(), writer_settings.buffer_size);
                                last_flush = Instant::now();
                                let _ = reply.send(result);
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
                                Self::update_queue_metrics(
                                    &writer_stats,
                                    pending.len(),
                                    rx.len(),
                                    writer_settings.buffer_size,
                                );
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
                                Self::update_queue_metrics(
                                    &writer_stats,
                                    pending.len(),
                                    rx.len(),
                                    writer_settings.buffer_size,
                                );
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
                                Self::update_queue_metrics(
                                    &writer_stats,
                                    pending.len(),
                                    rx.len(),
                                    writer_settings.buffer_size,
                                );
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
                            Self::update_queue_metrics(
                                &writer_stats,
                                pending.len(),
                                rx.len(),
                                writer_settings.buffer_size,
                            );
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
            metrics: None,
            mmap_cache,
            last_error,
        })
    }

    /// Add trade to storage buffer.
    #[inline]
    pub fn add_trade(&self, trade: StoredTrade) -> Result<()> {
        let Some(ref tx) = self.writer_tx else {
            return Err(TradingError::SystemError(
                "Storage writer not available".to_string(),
            ));
        };

        match tx.send_timeout(WriterMessage::Trade(trade), Duration::from_millis(10)) {
            Ok(()) => {
                self.record_enqueued_trade(tx);
                Ok(())
            }
            Err(crossbeam_channel::SendTimeoutError::Timeout(_)) => {
                let _ = self
                    .stats
                    .total_dropped_trades
                    .fetch_add(1, Ordering::Relaxed);
                counter!("storage_queue_drops_total").increment(1);
                Err(TradingError::BufferOverflow)
            }
            Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => Err(
                TradingError::SystemError("Storage writer disconnected".to_string()),
            ),
        }
    }

    /// Wait for bounded writer capacity without dropping a trade or blocking a Tokio worker.
    /// The caller must keep this future alive until it completes to retain the queued trade.
    pub async fn add_trade_async(&self, trade: StoredTrade) -> Result<()> {
        self.send_async(WriterMessage::Trade(trade)).await?;
        self.record_enqueued_trade(self.writer_tx.as_ref().unwrap());
        Ok(())
    }

    /// Complete only after the writer has merged, synced and published every recovered hour.
    /// Dropping the waiter does not cancel an accepted command; the writer still finishes it.
    pub async fn reconcile_day(&self, day: NaiveDate, trades: Vec<StoredTrade>) -> Result<usize> {
        let (reply, response) = tokio::sync::oneshot::channel();
        self.send_async(WriterMessage::Reconcile { day, trades, reply })
            .await?;
        response.await.map_err(|_| {
            TradingError::SystemError(
                "Storage writer stopped before acknowledging reconciliation".into(),
            )
        })?
    }

    async fn send_async(&self, mut message: WriterMessage) -> Result<()> {
        let tx = self
            .writer_tx
            .as_ref()
            .ok_or_else(|| TradingError::SystemError("Storage writer not available".into()))?;
        loop {
            match tx.try_send(message) {
                Ok(()) => return Ok(()),
                Err(crossbeam_channel::TrySendError::Full(returned)) => {
                    message = returned;
                    // Retain the command while the bounded writer queue drains.
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                    return Err(TradingError::SystemError(
                        "Storage writer disconnected".into(),
                    ));
                }
            }
        }
    }

    /// Add a trade while applying backpressure. Intended for finite CLI imports, not live feeds.
    pub fn add_trade_blocking(&self, trade: StoredTrade) -> Result<()> {
        let Some(ref tx) = self.writer_tx else {
            return Err(TradingError::SystemError(
                "Storage writer not available".to_string(),
            ));
        };
        tx.send(WriterMessage::Trade(trade))
            .map_err(|_| TradingError::SystemError("Storage writer disconnected".to_string()))?;
        self.record_enqueued_trade(tx);
        Ok(())
    }

    fn record_enqueued_trade(&self, tx: &Sender<WriterMessage>) {
        let _ = self.stats.total_trades.fetch_add(1, Ordering::Relaxed);
        Self::update_queue_metrics(
            &self.stats,
            self.stats.current_pending_size.load(Ordering::Relaxed),
            tx.len(),
            tx.capacity().unwrap_or_default(),
        );

        if let Some(ref metrics) = self.metrics {
            metrics.record_trade("stored", 0.0);
        }
    }

    fn update_queue_metrics(
        stats: &StorageStats,
        pending_size: usize,
        channel_depth: usize,
        capacity: usize,
    ) {
        let outstanding = pending_size.saturating_add(channel_depth);
        stats
            .current_buffer_size
            .store(outstanding, Ordering::Relaxed);
        stats
            .current_channel_depth
            .store(channel_depth, Ordering::Relaxed);
        stats
            .current_pending_size
            .store(pending_size, Ordering::Relaxed);
        let _ = stats
            .max_outstanding_trades
            .fetch_max(outstanding, Ordering::Relaxed);
        gauge!("storage_queue_depth").set(channel_depth as f64);
        gauge!("storage_pending_trades").set(pending_size as f64);
        gauge!("storage_outstanding_trades").set(outstanding as f64);
        gauge!("storage_queue_capacity").set(capacity as f64);
        let utilization = if capacity == 0 {
            0.0
        } else {
            channel_depth as f64 / capacity as f64
        };
        gauge!("storage_queue_utilization_ratio").set(utilization);
    }

    /// Force flush to disk
    pub fn flush(&self) -> Result<()> {
        if let Some(ref tx) = self.writer_tx {
            tx.send(WriterMessage::Flush).map_err(|_| {
                TradingError::SystemError(
                    "Failed to send flush command to storage writer".to_string(),
                )
            })?;
        }
        Ok(())
    }

    /// Internal buffer flush implementation
    fn flush_pending(
        pending: &mut Vec<StoredTrade>,
        data_dir: &Path,
        stats: &StorageStats,
        file_cache: &mut Option<(PathBuf, File)>,
        fsync_on_flush: bool,
    ) -> Result<()> {
        if pending.is_empty() {
            return Ok(());
        }

        let trades = std::mem::take(pending);

        let date = Utc::now().format("%Y-%m-%d").to_string();
        let hour = Utc::now().format("%H").to_string();
        let dir = data_dir.join(&date);

        if let Err(err) = fs::create_dir_all(&dir) {
            *pending = trades;
            return Err(TradingError::StorageError(err));
        }

        let file_path = dir.join(format!("trades_{}.jsonl", hour));

        // Reuse file handle if same path
        let file = match file_cache {
            Some((path, file)) if path == &file_path => file,
            _ => {
                let opened = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&file_path);

                match opened {
                    Ok(f) => {
                        *file_cache = Some((file_path.clone(), f));
                        &mut file_cache.as_mut().unwrap().1
                    }
                    Err(err) => {
                        *pending = trades;
                        return Err(TradingError::StorageError(err));
                    }
                }
            }
        };

        let mut bytes_written = 0;
        let mut failure = None;
        let mut remaining = Vec::new();

        for trade in trades {
            if failure.is_some() {
                remaining.push(trade);
                continue;
            }

            match serde_json::to_string(&trade) {
                Ok(json) => match writeln!(file, "{}", json) {
                    Ok(()) => {
                        bytes_written += json.len() + 1;
                    }
                    Err(err) => {
                        remaining.push(trade);
                        failure = Some(TradingError::StorageError(err));
                    }
                },
                Err(err) => {
                    remaining.push(trade);
                    failure = Some(TradingError::SerializationError(err));
                }
            }
        }

        if let Err(err) = file.flush() {
            failure = Some(TradingError::StorageError(err));
        }

        if fsync_on_flush {
            if let Err(err) = file.sync_all() {
                failure = Some(TradingError::StorageError(err));
            }
        }

        *pending = remaining;
        stats
            .current_buffer_size
            .store(pending.len(), Ordering::Relaxed);

        if let Some(err) = failure {
            return Err(err);
        }

        let _ = stats
            .total_bytes_written
            .fetch_add(bytes_written as u64, Ordering::Relaxed);
        let _ = stats.total_flushes.fetch_add(1, Ordering::Relaxed);
        stats
            .last_flush_time
            .store(Utc::now().timestamp_millis() as u64, Ordering::Relaxed);

        Ok(())
    }

    /// Load today's data using memory mapping for efficiency
    pub fn load_today_data(&self) -> Result<Vec<StoredTrade>> {
        let date = Utc::now().format("%Y-%m-%d").to_string();
        self.load_date_range(&date, &date)
    }

    /// Load data for specific date using memory mapping
    pub fn load_date_data(&self, date: &str) -> Result<Vec<StoredTrade>> {
        let dir = self.data_dir.join(date);
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut all_trades = Vec::new();

        for entry in fs::read_dir(&dir).map_err(TradingError::from)? {
            let entry = entry.map_err(TradingError::from)?;
            let path = entry.path();

            if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                let trades = self.load_file_mmap(&path)?;
                all_trades.extend(trades);
            }
        }

        all_trades.sort_unstable_by_key(|t| t.timestamp);
        Ok(all_trades)
    }

    /// Load a paginated date range without loading all trades into memory.
    pub fn load_date_range_paginated(
        &self,
        start_date: &str,
        end_date: &str,
        offset: usize,
        limit: usize,
        include_total: bool,
    ) -> Result<PaginatedTrades> {
        let start = chrono::NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
            .map_err(|_| TradingError::InvalidTradeData("Invalid start_date format".to_string()))?;
        let end = chrono::NaiveDate::parse_from_str(end_date, "%Y-%m-%d")
            .map_err(|_| TradingError::InvalidTradeData("Invalid end_date format".to_string()))?;

        let mut current = start;
        let mut total = 0usize;
        let mut trades = Vec::with_capacity(limit.min(1024));
        let target_end = offset.saturating_add(limit);
        let mut stop_early = false;

        'date_loop: while current <= end {
            let date_str = current.format("%Y-%m-%d").to_string();
            let dir = self.data_dir.join(&date_str);
            if dir.exists() {
                let mut files = Vec::new();
                for entry in fs::read_dir(&dir).map_err(TradingError::StorageError)? {
                    let entry = entry.map_err(TradingError::StorageError)?;
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                        files.push(path);
                    }
                }
                files.sort();

                for path in files {
                    let file = File::open(&path).map_err(TradingError::StorageError)?;
                    let reader = BufReader::new(file);
                    for line in reader.lines() {
                        let line = line.map_err(TradingError::StorageError)?;
                        if line.is_empty() {
                            continue;
                        }
                        if let Ok(trade) = serde_json::from_str::<StoredTrade>(&line) {
                            if total >= offset && trades.len() < limit {
                                trades.push(trade);
                            }
                            total += 1;

                            if !include_total && total >= target_end && trades.len() >= limit {
                                stop_early = true;
                                break;
                            }
                        }
                    }

                    if stop_early {
                        break;
                    }
                }
            }

            if stop_early {
                break 'date_loop;
            }

            match current.succ_opt() {
                Some(next) => current = next,
                None => break,
            }
        }

        Ok(PaginatedTrades {
            trades,
            total_available: if include_total { total } else { 0 },
            total_complete: include_total,
        })
    }

    /// Load file using memory mapping for zero-copy reads
    fn load_file_mmap(&self, path: &Path) -> Result<Vec<StoredTrade>> {
        let mut cache = self.mmap_cache.write();

        let mmap = if let Some(cached) = cache.get(path) {
            cached.clone()
        } else {
            let file = File::open(path).map_err(TradingError::from)?;
            let mmap = unsafe { MmapOptions::new().map(&file).map_err(TradingError::from)? };
            let mmap = Arc::new(mmap);
            let _ = cache.put(path.to_path_buf(), mmap.clone());
            mmap
        };

        drop(cache); // Release lock early

        let mut trades = Vec::new();
        let data = &mmap[..];

        for line in data.split(|&b| b == b'\n') {
            if !line.is_empty() {
                if let Ok(trade) = serde_json::from_slice::<StoredTrade>(line) {
                    trades.push(trade);
                }
            }
        }

        Ok(trades)
    }

    /// Load data for date range
    pub fn load_date_range(&self, start_date: &str, end_date: &str) -> Result<Vec<StoredTrade>> {
        let start = chrono::NaiveDate::parse_from_str(start_date, "%Y-%m-%d")
            .map_err(|_| TradingError::InvalidTradeData("Invalid start_date format".to_string()))?;
        let end = chrono::NaiveDate::parse_from_str(end_date, "%Y-%m-%d")
            .map_err(|_| TradingError::InvalidTradeData("Invalid end_date format".to_string()))?;

        let mut all_trades = Vec::new();
        let mut current = start;

        while current <= end {
            let date_str = current.format("%Y-%m-%d").to_string();
            let trades = self.load_date_data(&date_str)?;
            all_trades.extend(trades);
            current = current.succ_opt().unwrap_or(current);
        }

        Ok(all_trades)
    }

    /// Stream stored trades in an inclusive timestamp range without retaining the full range.
    pub fn visit_time_range<F>(&self, start_ms: u64, end_ms: u64, mut visitor: F) -> Result<usize>
    where
        F: FnMut(&StoredTrade),
    {
        if start_ms > end_ms {
            return Err(TradingError::InvalidTradeData(
                "trade time range start must not exceed end".to_string(),
            ));
        }
        let start_date = DateTime::<Utc>::from_timestamp_millis(start_ms as i64)
            .ok_or_else(|| TradingError::InvalidTradeData("invalid range start".to_string()))?
            .date_naive();
        let end_date = DateTime::<Utc>::from_timestamp_millis(end_ms as i64)
            .ok_or_else(|| TradingError::InvalidTradeData("invalid range end".to_string()))?
            .date_naive();

        let mut current = start_date;
        let mut visited = 0usize;
        while current <= end_date {
            let dir = self.data_dir.join(current.format("%Y-%m-%d").to_string());
            if dir.exists() {
                let mut files = Vec::new();
                for entry in fs::read_dir(&dir).map_err(TradingError::StorageError)? {
                    let path = entry.map_err(TradingError::StorageError)?.path();
                    if path.extension().and_then(|value| value.to_str()) == Some("jsonl") {
                        files.push(path);
                    }
                }
                files.sort();

                for path in files {
                    let reader =
                        BufReader::new(File::open(path).map_err(TradingError::StorageError)?);
                    for line in reader.lines() {
                        let line = line.map_err(TradingError::StorageError)?;
                        let Ok(trade) = serde_json::from_str::<StoredTrade>(&line) else {
                            continue;
                        };
                        if (start_ms..=end_ms).contains(&trade.timestamp) {
                            visitor(&trade);
                            visited += 1;
                        }
                    }
                }
            }

            let Some(next) = current.succ_opt() else {
                break;
            };
            current = next;
        }

        Ok(visited)
    }

    /// Get storage statistics
    #[inline]
    #[must_use]
    pub fn stats(&self) -> &StorageStats {
        &self.stats
    }

    /// Last write error reported by the writer, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.last_error.read().clone()
    }

    /// Get the storage directory path.
    #[must_use]
    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }

    /// Attach a metrics collector for storage write tracking.
    pub fn set_metrics(&mut self, metrics: Arc<MetricsCollector>) {
        self.metrics = Some(metrics);
    }

    fn record_write_error(
        stats: &StorageStats,
        last_error: &Arc<RwLock<Option<String>>>,
        error: &TradingError,
    ) {
        let _ = stats.total_write_errors.fetch_add(1, Ordering::Relaxed);
        *last_error.write() = Some(error.to_string());
    }

    /// Count one market's storage without traversing the nested namespace for other pairs.
    pub fn dir_size_bytes(path: &Path) -> u64 {
        let mut total: u64 = 0;
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(_) => return 0,
        };

        for entry in entries.flatten() {
            if entry.file_name() == "markets" {
                continue;
            }
            let entry_path = entry.path();
            if entry_path.is_dir() {
                total = total.saturating_add(Self::dir_size_bytes(&entry_path));
            } else if let Ok(metadata) = entry.metadata() {
                total = total.saturating_add(metadata.len());
            }
        }

        total
    }
}

impl Drop for DataStorage {
    fn drop(&mut self) {
        // Signal shutdown to writer thread
        if let Some(tx) = self.writer_tx.take() {
            let _ = tx.send(WriterMessage::Shutdown);
        }

        // Wait for writer thread to finish
        if let Some(handle) = self.writer_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    fn reconciliation_storage(path: &Path) -> DataStorage {
        DataStorage::new(
            path,
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 3600,
                fsync_on_flush: false,
            },
        )
        .unwrap()
    }
    fn recovered_trade(hour: u32, price: u64) -> StoredTrade {
        let time = NaiveDate::from_ymd_opt(2026, 10, 30)
            .unwrap()
            .and_hms_opt(hour, 59, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis() as u64;
        StoredTrade::new(price, 1, false, time)
    }

    #[tokio::test]
    async fn reconciliation_waits_for_ack_and_propagates_writer_failure_or_lost_reply() {
        let directory = tempdir().unwrap();
        let mut storage = reconciliation_storage(directory.path());
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let (tx, rx) = bounded(1);
        let original = storage.writer_tx.replace(tx);
        for lost_reply in [false, true] {
            let operation = storage.reconcile_day(day, vec![recovered_trade(1, 100)]);
            tokio::pin!(operation);
            assert!(
                tokio::time::timeout(Duration::from_millis(10), &mut operation)
                    .await
                    .is_err()
            );
            let WriterMessage::Reconcile { reply, .. } = rx.try_recv().unwrap() else {
                panic!("expected reconciliation");
            };
            if lost_reply {
                drop(reply);
            } else {
                reply
                    .send(Err(TradingError::StorageError(std::io::Error::other(
                        "injected write failure",
                    ))))
                    .unwrap();
            }
            let error = operation.await.unwrap_err();
            assert!(error.to_string().contains(if lost_reply {
                "before acknowledging"
            } else {
                "injected write failure"
            }));
        }
        drop(rx);
        assert!(storage
            .reconcile_day(day, vec![])
            .await
            .unwrap_err()
            .to_string()
            .contains("disconnected"));
        storage.writer_tx = original;
    }

    #[tokio::test]
    async fn reconciliation_ack_is_readable_in_its_original_day_and_refreshes_cached_maps() {
        let directory = tempdir().unwrap();
        let storage = reconciliation_storage(directory.path());
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let first = recovered_trade(1, 100);
        assert_eq!(
            storage
                .reconcile_day(day, vec![first.clone()])
                .await
                .unwrap(),
            1
        );
        assert_eq!(storage.load_date_data("2026-10-30").unwrap().len(), 1); // Cache old inode.
        let second = recovered_trade(1, 200);
        assert_eq!(
            storage
                .reconcile_day(day, vec![first.clone(), second.clone()])
                .await
                .unwrap(),
            1
        );
        assert_eq!(storage.load_date_data("2026-10-30").unwrap().len(), 2);
        assert_eq!(
            storage
                .reconcile_day(day, vec![first, second])
                .await
                .unwrap(),
            0
        );
        drop(storage);
        let reopened = reconciliation_storage(directory.path());
        assert_eq!(reopened.load_date_data("2026-10-30").unwrap().len(), 2);
    }

    #[tokio::test]
    async fn reconciliation_deduplicates_across_receipt_hours_and_retains_existing_rows() {
        let directory = tempdir().unwrap();
        let day_path = directory.path().join("2026-10-30");
        fs::create_dir_all(&day_path).unwrap();
        let late = recovered_trade(1, 100);
        let row = serde_json::to_string(&late).unwrap();
        fs::write(day_path.join("trades_02.jsonl"), format!("{row}\n{row}\n")).unwrap();
        let storage = reconciliation_storage(directory.path());
        assert_eq!(
            storage
                .reconcile_day(
                    NaiveDate::from_ymd_opt(2026, 10, 30).unwrap(),
                    vec![late, recovered_trade(2, 200)]
                )
                .await
                .unwrap(),
            1
        );
        assert_eq!(storage.load_date_data("2026-10-30").unwrap().len(), 3);
        assert!(!day_path.join("trades_01.jsonl").exists());
    }

    #[tokio::test]
    async fn partial_reconciliation_failure_is_retryable_without_duplicate_committed_hours() {
        let directory = tempdir().unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let failure_path = directory
            .path()
            .join("2026-10-30/trades_02.jsonl.reconcile.tmp");
        fs::create_dir_all(&failure_path).unwrap();
        let storage = reconciliation_storage(directory.path());
        let trades = vec![recovered_trade(1, 100), recovered_trade(2, 200)];
        assert!(storage.reconcile_day(day, trades.clone()).await.is_err());
        assert_eq!(storage.load_date_data("2026-10-30").unwrap().len(), 1);
        assert!(storage.last_error().is_some());
        fs::remove_dir(failure_path).unwrap();
        assert_eq!(storage.reconcile_day(day, trades).await.unwrap(), 1);
        assert_eq!(storage.load_date_data("2026-10-30").unwrap().len(), 2);
    }

    #[tokio::test]
    async fn reconciliation_rejects_wrong_day_before_writing_and_keeps_malformed_files_intact() {
        let directory = tempdir().unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let storage = reconciliation_storage(directory.path());
        assert!(storage
            .reconcile_day(day.succ_opt().unwrap(), vec![recovered_trade(1, 100)])
            .await
            .is_err());
        assert!(!directory.path().join("2026-10-31").exists());
        let path = directory.path().join("2026-10-30/trades_01.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "incomplete old record").unwrap();
        assert!(storage
            .reconcile_day(day, vec![recovered_trade(1, 100)])
            .await
            .is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "incomplete old record");
    }

    #[test]
    fn test_storage_basic() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();

        let trade = StoredTrade::new(10000, 100000000, true, 1234567890);
        storage.add_trade(trade.clone()).unwrap();

        // Force flush
        storage.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));

        assert_eq!(storage.stats().total_trades.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn blocking_import_is_durable_when_storage_is_dropped() {
        let dir = tempdir().unwrap();
        let settings = StorageSettings {
            buffer_size: 1,
            flush_interval_secs: 60,
            fsync_on_flush: false,
        };
        {
            let storage = DataStorage::new(dir.path(), settings.clone()).unwrap();
            for index in 0..4 {
                storage
                    .add_trade_blocking(StoredTrade::new(
                        10_000 + index,
                        100_000_000,
                        false,
                        1_700_000_000_000 + index,
                    ))
                    .unwrap();
            }
        }

        let storage = DataStorage::new(dir.path(), settings).unwrap();
        assert_eq!(storage.load_today_data().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn async_enqueue_retains_trade_through_a_slow_writer_and_reports_disconnect() {
        let dir = tempdir().unwrap();
        let mut storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 1,
                flush_interval_secs: 60,
                fsync_on_flush: false,
            },
        )
        .unwrap();
        // Hold the consumer still longer than the old 10ms timeout. A current-thread
        // runtime also verifies that a waiting enqueue doesn't block other async work.
        let (tx, rx) = bounded(1);
        tx.send(WriterMessage::Trade(StoredTrade::new(1, 1, false, 1)))
            .unwrap();
        let original = storage.writer_tx.replace(tx);
        {
            let enqueue = storage.add_trade_async(StoredTrade::new(2, 1, false, 2));
            tokio::pin!(enqueue);
            assert!(
                tokio::time::timeout(Duration::from_millis(30), &mut enqueue)
                    .await
                    .is_err()
            );
            assert_eq!(
                storage.stats.total_dropped_trades.load(Ordering::Relaxed),
                0
            );
            assert_eq!(rx.len(), 1);
            let _ = rx.recv().unwrap();
            tokio::time::timeout(Duration::from_secs(1), enqueue)
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(rx.recv().unwrap(), WriterMessage::Trade(trade) if trade.price == 2));
        }
        assert_eq!(storage.stats.total_trades.load(Ordering::Relaxed), 1);
        drop(rx);
        assert!(
            matches!(storage.add_trade_async(StoredTrade::new(3, 1, false, 3)).await,
            Err(TradingError::SystemError(message)) if message.contains("disconnected"))
        );
        storage.writer_tx = original;
    }

    #[tokio::test]
    async fn live_writer_absorbs_a_burst_without_drops() {
        let dir = tempdir().unwrap();
        let settings = StorageSettings {
            buffer_size: 8,
            flush_interval_secs: 60,
            fsync_on_flush: false,
        };
        let storage = DataStorage::new(dir.path(), settings.clone()).unwrap();
        for index in 0..2_000 {
            storage
                .add_trade_async(StoredTrade::new(
                    10_000 + index,
                    100_000_000,
                    false,
                    1_700_000_000_000 + index,
                ))
                .await
                .unwrap();
        }
        assert_eq!(
            storage.stats().total_dropped_trades.load(Ordering::Relaxed),
            0
        );
        drop(storage);

        let storage = DataStorage::new(dir.path(), settings).unwrap();
        assert_eq!(storage.load_today_data().unwrap().len(), 2_000);
    }

    #[test]
    fn test_storage_load() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();

        // Add some trades
        for i in 0..10 {
            let trade = StoredTrade::new(10000 + i, 100000000, i % 2 == 0, 1234567890 + i);
            storage.add_trade(trade).unwrap();
        }

        storage.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));

        // Load today's data
        let trades = storage.load_today_data().unwrap();
        assert_eq!(trades.len(), 10);
    }

    #[test]
    fn test_storage_paginated_range() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();

        for i in 0..10 {
            let trade = StoredTrade::new(10000 + i, 100000000, i % 2 == 0, 1234567890 + i);
            storage.add_trade(trade).unwrap();
        }

        storage.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));

        let today = Utc::now().format("%Y-%m-%d").to_string();
        let result = storage
            .load_date_range_paginated(&today, &today, 2, 3, true)
            .unwrap();

        assert_eq!(result.total_available, 10);
        assert_eq!(result.trades.len(), 3);
    }

    #[test]
    fn test_storage_paginated_range_without_total() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();

        for i in 0..10 {
            let trade = StoredTrade::new(10000 + i, 100000000, i % 2 == 0, 1234567890 + i);
            storage.add_trade(trade).unwrap();
        }

        storage.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));

        let today = Utc::now().format("%Y-%m-%d").to_string();
        let result = storage
            .load_date_range_paginated(&today, &today, 0, 4, false)
            .unwrap();

        assert_eq!(result.total_available, 0);
        assert!(!result.total_complete);
        assert_eq!(result.trades.len(), 4);
    }

    #[test]
    fn test_storage_fsync_persists_on_restart() {
        let dir = tempdir().unwrap();
        let settings = StorageSettings {
            buffer_size: 16,
            flush_interval_secs: 1,
            fsync_on_flush: true,
        };

        {
            let storage = DataStorage::new(dir.path(), settings.clone()).unwrap();
            let trade = StoredTrade::new(12345, 100000000, false, 1700000000000);
            storage.add_trade(trade).unwrap();
            storage.flush().unwrap();
            std::thread::sleep(Duration::from_millis(200));
        }

        let storage = DataStorage::new(dir.path(), settings).unwrap();
        let trades = storage.load_today_data().unwrap();
        assert_eq!(trades.len(), 1);
    }

    #[test]
    fn test_storage_rejects_invalid_settings() {
        let dir = tempdir().unwrap();
        let bad_settings = StorageSettings {
            buffer_size: 0,
            flush_interval_secs: 1,
            fsync_on_flush: false,
        };
        assert!(DataStorage::new(dir.path(), bad_settings).is_err());

        let bad_settings = StorageSettings {
            buffer_size: 1,
            flush_interval_secs: 0,
            fsync_on_flush: false,
        };
        assert!(DataStorage::new(dir.path(), bad_settings).is_err());
    }

    #[test]
    fn visits_only_trades_inside_timestamp_range() {
        let dir = tempdir().unwrap();
        let settings = StorageSettings {
            buffer_size: 16,
            flush_interval_secs: 1,
            fsync_on_flush: false,
        };
        let now = Utc::now().timestamp_millis() as u64;
        {
            let storage = DataStorage::new(dir.path(), settings.clone()).unwrap();
            storage
                .add_trade_blocking(StoredTrade::new(10_000, 100_000_000, false, now - 10))
                .unwrap();
            storage
                .add_trade_blocking(StoredTrade::new(20_000, 100_000_000, false, now))
                .unwrap();
        }

        let storage = DataStorage::new(dir.path(), settings).unwrap();
        let mut prices = Vec::new();
        let visited = storage
            .visit_time_range(now - 5, now + 5, |trade| prices.push(trade.price))
            .unwrap();
        assert_eq!(visited, 1);
        assert_eq!(prices, vec![20_000]);
    }
}
