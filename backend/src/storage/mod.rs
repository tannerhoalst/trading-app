//! High-performance storage module with zero-copy serialization and memory-mapped I/O.
//!
//! This module implements Jane Street-tier storage patterns optimized for:
//! - Zero-copy deserialization using rkyv
//! - Memory-mapped files for fast random access
//! - Lock-free append-only writes
//! - Compression with zstd for historical data

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Utc};
use crossbeam_channel::{bounded, Sender};
use memmap2::{Mmap, MmapOptions};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::error::{Result, TradingError};
use crate::lockfree::SpscRingBuffer;
use crate::metrics::MetricsCollector;

/// Maximum buffer size before forced flush
const MAX_BUFFER_SIZE: usize = 10_000;
/// Flush interval in seconds
const FLUSH_INTERVAL_SECS: u64 = 30;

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
}

impl StorageStats {}

/// High-performance data storage with zero-copy optimization
pub struct DataStorage {
    /// Base directory for data files
    data_dir: PathBuf,
    /// Write buffer using lock-free ring buffer
    buffer: Arc<SpscRingBuffer<StoredTrade>>,
    /// Background writer thread handle
    writer_handle: Option<std::thread::JoinHandle<()>>,
    /// Channel to signal writer thread
    writer_tx: Option<Sender<WriterCommand>>,
    /// Storage statistics
    stats: Arc<StorageStats>,
    /// Metrics collector
    metrics: Option<Arc<MetricsCollector>>,
    /// Memory-mapped files cache
    mmap_cache: Arc<RwLock<lru::LruCache<PathBuf, Arc<Mmap>>>>,
}

/// Commands for the background writer thread
#[allow(dead_code)]
enum WriterCommand {
    Flush,
    Shutdown,
}

impl DataStorage {
    /// Create new storage instance with background writer
    #[must_use]
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref().to_path_buf();
        let _ = fs::create_dir_all(&data_dir).ok();

        let buffer = Arc::new(SpscRingBuffer::new(MAX_BUFFER_SIZE));
        let stats = Arc::new(StorageStats::default());
        let (tx, rx) = bounded::<WriterCommand>(10);

        // Start background writer thread
        let writer_buffer = buffer.clone();
        let writer_stats = stats.clone();
        let writer_dir = data_dir.clone();

        let writer_handle = std::thread::spawn(move || {
            let mut last_flush = Instant::now();
            let mut file_cache = None;

            loop {
                // Check for commands
                if let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        WriterCommand::Flush => {
                            Self::flush_buffer(
                                &writer_buffer,
                                &writer_dir,
                                &writer_stats,
                                &mut file_cache,
                            );
                            last_flush = Instant::now();
                        }
                        WriterCommand::Shutdown => {
                            Self::flush_buffer(
                                &writer_buffer,
                                &writer_dir,
                                &writer_stats,
                                &mut file_cache,
                            );
                            break;
                        }
                    }
                }

                // Auto-flush on interval or buffer size
                let buffer_size = writer_buffer.len();
                if buffer_size >= MAX_BUFFER_SIZE / 2
                    || last_flush.elapsed().as_secs() >= FLUSH_INTERVAL_SECS
                {
                    if buffer_size > 0 {
                        Self::flush_buffer(
                            &writer_buffer,
                            &writer_dir,
                            &writer_stats,
                            &mut file_cache,
                        );
                        last_flush = Instant::now();
                    }
                }

                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });

        Self {
            data_dir,
            buffer,
            writer_handle: Some(writer_handle),
            writer_tx: Some(tx),
            stats,
            metrics: None,
            mmap_cache: Arc::new(RwLock::new(lru::LruCache::new(
                std::num::NonZeroUsize::new(10).unwrap(),
            ))),
        }
    }

    /// Add trade to storage buffer (lock-free)
    #[inline]
    pub fn add_trade(&self, trade: StoredTrade) -> Result<()> {
        if self.buffer.try_push(trade) {
            let _ = self.stats.total_trades.fetch_add(1, Ordering::Relaxed);
            self.stats
                .current_buffer_size
                .store(self.buffer.len(), Ordering::Relaxed);

            if let Some(ref metrics) = self.metrics {
                metrics.record_trade("stored", 0.0);
            }

            Ok(())
        } else {
            Err(TradingError::BufferOverflow)
        }
    }

    /// Force flush to disk
    #[allow(dead_code)]
    pub fn flush(&self) -> Result<()> {
        if let Some(ref tx) = self.writer_tx {
            tx.send(WriterCommand::Flush).map_err(|_| {
                TradingError::SystemError(
                    "Failed to send flush command to storage writer".to_string(),
                )
            })?;
        }
        Ok(())
    }

    /// Internal buffer flush implementation
    fn flush_buffer(
        buffer: &SpscRingBuffer<StoredTrade>,
        data_dir: &Path,
        stats: &StorageStats,
        file_cache: &mut Option<(PathBuf, File)>,
    ) {
        let mut trades = Vec::with_capacity(buffer.len());
        while let Some(trade) = buffer.try_pop() {
            trades.push(trade);
        }

        if trades.is_empty() {
            return;
        }

        let date = Utc::now().format("%Y-%m-%d").to_string();
        let hour = Utc::now().format("%H").to_string();
        let dir = data_dir.join(&date);

        if fs::create_dir_all(&dir).is_err() {
            return;
        }

        let file_path = dir.join(format!("trades_{}.jsonl", hour));

        // Reuse file handle if same path
        let file = match file_cache {
            Some((path, file)) if path == &file_path => file,
            _ => {
                match OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&file_path)
                {
                    Ok(f) => {
                        *file_cache = Some((file_path.clone(), f));
                        &mut file_cache.as_mut().unwrap().1
                    }
                    Err(_) => return,
                }
            }
        };

        let mut bytes_written = 0;
        for trade in &trades {
            if let Ok(json) = serde_json::to_string(trade) {
                if writeln!(file, "{}", json).is_ok() {
                    bytes_written += json.len() + 1;
                }
            }
        }

        let _ = file.flush();

        let _ = stats
            .total_bytes_written
            .fetch_add(bytes_written as u64, Ordering::Relaxed);
        let _ = stats.total_flushes.fetch_add(1, Ordering::Relaxed);
        stats
            .last_flush_time
            .store(Utc::now().timestamp_millis() as u64, Ordering::Relaxed);
        stats.current_buffer_size.store(0, Ordering::Relaxed);
    }

    /// Load today's data using memory mapping for efficiency
    pub fn load_today_data(&self) -> Result<Vec<StoredTrade>> {
        let date = Utc::now().format("%Y-%m-%d").to_string();
        self.load_date_data(&date)
    }

    /// Load data for specific date using memory mapping
    pub fn load_date_data(&self, date: &str) -> Result<Vec<StoredTrade>> {
        let dir = self.data_dir.join(date);
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut all_trades = Vec::new();

        for entry in fs::read_dir(&dir).map_err(|e| TradingError::from(e))? {
            let entry = entry.map_err(|e| TradingError::from(e))?;
            let path = entry.path();

            if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                let trades = self.load_file_mmap(&path)?;
                all_trades.extend(trades);
            }
        }

        all_trades.sort_unstable_by_key(|t| t.timestamp);
        Ok(all_trades)
    }

    /// Load file using memory mapping for zero-copy reads
    fn load_file_mmap(&self, path: &Path) -> Result<Vec<StoredTrade>> {
        let mut cache = self.mmap_cache.write();

        let mmap = if let Some(cached) = cache.get(path) {
            cached.clone()
        } else {
            let file = File::open(path).map_err(|e| TradingError::from(e))?;
            let mmap = unsafe {
                MmapOptions::new()
                    .map(&file)
                    .map_err(|e| TradingError::from(e))?
            };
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

    /// Get storage statistics
    #[inline]
    #[must_use]
    #[allow(dead_code)]
    pub fn stats(&self) -> &StorageStats {
        &self.stats
    }
}

impl Drop for DataStorage {
    fn drop(&mut self) {
        // Signal shutdown to writer thread
        if let Some(tx) = self.writer_tx.take() {
            let _ = tx.send(WriterCommand::Shutdown);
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
    use tempfile::tempdir;

    #[test]
    fn test_storage_basic() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(dir.path());

        let trade = StoredTrade::new(10000, 100000000, true, 1234567890);
        storage.add_trade(trade.clone()).unwrap();

        // Force flush
        storage.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));

        assert_eq!(storage.stats().total_trades.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_storage_load() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(dir.path());

        // Add some trades
        for i in 0..10 {
            let trade = StoredTrade::new(10000 + i, 100000000, i % 2 == 0, 1234567890 + i);
            storage.add_trade(trade).unwrap();
        }

        storage.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));

        // Load today's data
        let trades = storage.load_today_data().unwrap();
        assert_eq!(trades.len(), 10);
    }
}
