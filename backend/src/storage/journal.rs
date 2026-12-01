//! Append-only, checksummed journals. Enqueue is bounded; commit acknowledgement follows fsync.
//! Complete records survive restart, a torn final record is truncated, interior corruption fails closed.
use crate::domain::{MarketKind, NormalizedTrade, TotalData, Venue};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    thread,
};
use tokio::sync::{mpsc, oneshot};

pub const JOURNAL_SCHEMA: u16 = 2;
const SEGMENT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RECORD: usize = 64 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Commit {
        through_sequence: u64,
        through_hash: String,
        durable_at_ms: u64,
    },
    Trade {
        trade: NormalizedTrade,
    },
    OpenInterest {
        venue: Venue,
        value_base: f64,
        exchange_time_ms: u64,
    },
    PerpetualPrice {
        venue: Venue,
        price: f64,
        exchange_time_ms: u64,
    },
    Funding {
        venue: Venue,
        rate_8h: f64,
        exchange_time_ms: u64,
    },
    Feed {
        venue: Venue,
        market: MarketKind,
        status: String,
    },
    Minutes {
        rows: Vec<TotalData>,
        raw_committed_through: u64,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feed_health: Option<Vec<FeedEvidence>>,
    },
}

impl Event {
    // serde_json otherwise turns non-finite floats into null, creating unreadable or lossy records.
    fn finite(&self) -> bool {
        let all = |values: &[f64]| values.iter().all(|v| v.is_finite());
        match self {
            Self::Trade { trade } => all(&[trade.price, trade.quantity_base]),
            Self::OpenInterest { value_base, .. } => value_base.is_finite(),
            Self::PerpetualPrice { price, .. } => price.is_finite(),
            Self::Funding { rate_8h, .. } => rate_8h.is_finite(),
            Self::Feed { .. } | Self::Commit { .. } => true,
            Self::Minutes { rows, .. } => rows.iter().all(|r| {
                all(&[
                    r.candle.open,
                    r.candle.high,
                    r.candle.low,
                    r.candle.close,
                    r.candle.volume,
                    r.open_interest,
                    r.cumulative_perp_volume_delta,
                    r.cumulative_spot_volume_delta,
                ]) && r.funding.funding_rate.is_none_or(f64::is_finite)
                    && r.perp_bands.as_ref().is_none_or(|m| {
                        m.venues
                            .iter()
                            .flatten()
                            .all(|b| all(&[b.high, b.low, b.close, b.volume]))
                    })
                    && r.oi_five_minute
                        .is_none_or(|c| c.close.is_finite() && c.open.is_none_or(f64::is_finite))
                    && r.open_interest_ohlc
                        .is_none_or(|c| all(&[c.open, c.high, c.low, c.close]))
                    && r.trade_delta.is_none_or(|d| {
                        all(&[d.perp, d.spot])
                            && d.perp_volume.is_none_or(f64::is_finite)
                            && d.spot_volume.is_none_or(f64::is_finite)
                    })
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub schema_version: u16,
    pub symbol: String,
    pub sequence: u64,
    /// Append time is not durability or feature publication time. Alias reads legacy records.
    #[serde(alias = "available_at_ms")]
    pub appended_at_ms: u64,
    /// Derived from the following validated commit marker, never inferred from append time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable_at_ms: Option<u64>,
    pub received_at_ms: u64,
    pub event: Event,
    pub previous_hash: String,
    pub checksum: String,
}
impl Record {
    fn digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&(
            self.schema_version,
            &self.symbol,
            self.sequence,
            self.appended_at_ms,
            self.received_at_ms,
            &self.event,
            &self.previous_hash,
        ))
        .map_err(|e| e.to_string())?;
        Ok(hash(&bytes))
    }
}
pub fn hash(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

enum Command {
    Append(Event, u64, Option<oneshot::Sender<Result<u64>>>),
    Flush(oneshot::Sender<Result<u64>>),
}
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FeedEvidence {
    pub key: String,
    pub received_at_ms: u64,
    pub connected: bool,
}
impl FeedEvidence {
    pub(crate) fn active(&self) -> bool {
        !matches!(
            self.key.as_str(),
            "coinbase:perpetual" | "coinbase:funding" | "coinbase:open_interest"
        )
    }
}
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CommitHead {
    pub sequence: u64,
    pub available_at_ms: u64,
    pub checksum: String,
    pub feed_health: Vec<FeedEvidence>,
}

struct Inner {
    sender: Option<mpsc::Sender<Command>>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    failed: Arc<AtomicBool>,
    committed: Arc<AtomicU64>,
    head: Arc<RwLock<CommitHead>>,
    directory: PathBuf,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}
#[derive(Clone)]
pub struct Journal(Arc<Inner>);
impl Journal {
    pub fn open(directory: impl AsRef<Path>, symbol: &str) -> Result<Self> {
        let directory = directory.as_ref().to_owned();
        let writer = Writer::open(&directory, symbol)?;
        let committed = Arc::new(AtomicU64::new(writer.sequence));
        let failed = Arc::new(AtomicBool::new(false));
        let head = Arc::new(RwLock::new(writer.head()));
        let worker_head = head.clone();
        let (sender, receiver) = mpsc::channel(8192);
        let (state, progress) = (failed.clone(), committed.clone());
        let worker = thread::Builder::new()
            .name("research-journal".into())
            .spawn(move || run(writer, receiver, state, progress, worker_head))
            .map_err(|e| e.to_string())?;
        Ok(Self(Arc::new(Inner {
            sender: Some(sender),
            worker: Mutex::new(Some(worker)),
            failed,
            committed,
            head,
            directory,
        })))
    }
    pub fn directory(&self) -> &Path {
        &self.0.directory
    }
    pub fn committed_head(&self) -> CommitHead {
        self.0.head.read().unwrap().clone()
    }
    pub fn committed_sequence(&self) -> u64 {
        self.0.committed.load(Ordering::Acquire)
    }
    pub async fn enqueue(&self, event: Event, received_at_ms: u64) -> Result<()> {
        self.send(Command::Append(event, received_at_ms, None))
            .await
    }
    pub async fn append_committed(&self, event: Event, received_at_ms: u64) -> Result<u64> {
        let (tx, rx) = oneshot::channel();
        self.send(Command::Append(event, received_at_ms, Some(tx)))
            .await?;
        rx.await
            .map_err(|_| "journal acknowledgement lost".to_string())?
    }
    pub async fn flush(&self) -> Result<u64> {
        let (tx, rx) = oneshot::channel();
        self.send(Command::Flush(tx)).await?;
        rx.await
            .map_err(|_| "journal acknowledgement lost".to_string())?
    }
    async fn send(&self, command: Command) -> Result<()> {
        if let Command::Append(event, ..) = &command {
            if matches!(event, Event::Commit { .. }) {
                return Err("commit markers are writer-owned".into());
            }
            if !event.finite() {
                return Err("non-finite journal input rejected".into());
            }
        }
        if self.0.failed.load(Ordering::Acquire) {
            return Err("journal writer failed".into());
        }
        self.0
            .sender
            .as_ref()
            .unwrap()
            .send(command)
            .await
            .map_err(|_| "journal writer unavailable".into())
    }
}
fn run(
    mut writer: Writer,
    mut receiver: mpsc::Receiver<Command>,
    failed: Arc<AtomicBool>,
    committed: Arc<AtomicU64>,
    head: Arc<RwLock<CommitHead>>,
) {
    while let Some(first) = receiver.blocking_recv() {
        // Group commit bounds syscall load while keeping queues bounded.
        std::thread::sleep(std::time::Duration::from_millis(2));
        let started = std::time::Instant::now();
        let mut batch = vec![first];
        while batch.len() < 256 {
            match receiver.try_recv() {
                Ok(command) => batch.push(command),
                Err(_) => break,
            }
        }
        let mut acknowledgements = Vec::new();
        let mut oldest_receipt = u64::MAX;
        let result = (|| {
            for command in batch {
                match command {
                    Command::Append(event, received, ack) => {
                        if let Some(ack) = ack {
                            acknowledgements.push(ack);
                        }
                        oldest_receipt = oldest_receipt.min(received);
                        writer.append(event, received)?;
                    }
                    Command::Flush(ack) => acknowledgements.push(ack),
                }
            }
            writer.commit()?;
            Ok(writer.sequence)
        })();
        if let Ok(sequence) = result {
            *head.write().unwrap() = writer.head();
            committed.store(sequence, Ordering::Release);
            if oldest_receipt != u64::MAX {
                metrics::histogram!("research_receipt_to_commit_seconds", "journal" => writer.directory.file_name().unwrap().to_string_lossy().into_owned())
                    .record(crate::domain::time::current_unix_time().saturating_sub(oldest_receipt) as f64 / 1000.0);
            }
            metrics::gauge!("research_journal_committed_sequence", "symbol" => writer.symbol.clone(), "journal" => writer.directory.file_name().unwrap().to_string_lossy().into_owned()).set(sequence as f64);
            metrics::histogram!("research_journal_commit_seconds")
                .record(started.elapsed().as_secs_f64());
        }
        for ack in acknowledgements {
            let _ = ack.send(result.clone());
        }
        if let Err(error) = result {
            failed.store(true, Ordering::Release);
            metrics::counter!("research_journal_write_failures_total").increment(1);
            tracing::error!(%error, "research journal failed; publication must stop");
            break;
        }
    }
}
struct Writer {
    directory: PathBuf,
    symbol: String,
    file: File,
    _lock: File,
    sequence: u64,
    last_time: u64,
    last_hash: String,
    bytes: u64,
    durable_sequence: u64,
    durable_at_ms: u64,
    feed_health: Vec<FeedEvidence>,
}
impl Writer {
    fn head(&self) -> CommitHead {
        CommitHead {
            sequence: self.sequence,
            available_at_ms: self.durable_at_ms,
            feed_health: self.feed_health.clone(),
            checksum: self.last_hash.clone(),
        }
    }
    fn open(directory: &Path, symbol: &str) -> Result<Self> {
        std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("writer.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("journal already owned: {e}"))?;
        let paths = segments(directory)?;
        let path = paths
            .last()
            .cloned()
            .unwrap_or_else(|| directory.join(format!("{:020}.jsonl", 1)));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| e.to_string())?;
        // Validate the complete chain at startup. Only the active segment may have a torn tail.
        let mut sequence = 0;
        let mut time = 0;
        let mut checksum = String::new();
        let mut offset = 0;
        let mut durable_sequence = 0;
        let mut durable_at_ms = 0;
        for segment in &paths {
            let mut reader = BufReader::new(File::open(segment).map_err(|e| e.to_string())?);
            offset = 0;
            loop {
                let mut bytes = Vec::new();
                let size = reader
                    .by_ref()
                    .take((MAX_RECORD + 1) as u64)
                    .read_until(b'\n', &mut bytes)
                    .map_err(|e| e.to_string())?;
                if size == 0 {
                    break;
                }
                if size > MAX_RECORD {
                    return Err("journal record exceeds limit".into());
                }
                if bytes.last() != Some(&b'\n') {
                    if segment != &path {
                        return Err("incomplete sealed journal segment".into());
                    }
                    file.set_len(offset).map_err(|e| e.to_string())?;
                    break;
                }
                let record: Record = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("corrupt journal record: {e}"))?;
                validate(&record, symbol, Some((sequence, checksum.as_str(), time)))?;
                if let Event::Commit {
                    durable_at_ms: at, ..
                } = &record.event
                {
                    durable_sequence = record.sequence;
                    durable_at_ms = *at;
                }
                sequence = record.sequence;
                time = record.appended_at_ms;
                checksum = record.checksum;
                offset += size as u64;
            }
        }
        file.sync_all().map_err(|e| e.to_string())?;
        file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        File::open(directory)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let mut writer = Self {
            directory: directory.to_owned(),
            symbol: symbol.into(),
            file,
            _lock: lock,
            sequence,
            last_time: time,
            last_hash: checksum,
            bytes: offset,
            durable_sequence,
            durable_at_ms,
            feed_health: Vec::new(),
        };
        // A legacy or crash tail has no proof of its original durability time. Preserve
        // its bytes and certify it only now, after recovery has synced it.
        writer.commit()?;
        Ok(writer)
    }
    fn commit(&mut self) -> Result<()> {
        self.commit_with(|file| file.sync_data())
    }
    fn commit_with(&mut self, sync: impl FnOnce(&File) -> std::io::Result<()>) -> Result<()> {
        if self.sequence == self.durable_sequence {
            return Ok(());
        }
        sync(&self.file).map_err(|e| e.to_string())?;
        let durable_at_ms = crate::domain::time::current_unix_time()
            .max(self.last_time)
            .max(self.durable_at_ms);
        self.append(
            Event::Commit {
                through_sequence: self.sequence,
                through_hash: self.last_hash.clone(),
                durable_at_ms,
            },
            durable_at_ms,
        )?;
        self.file.sync_data().map_err(|e| e.to_string())?;
        self.durable_sequence = self.sequence;
        self.durable_at_ms = durable_at_ms;
        Ok(())
    }
    fn observe(&mut self, event: &Event, received: u64) {
        let (venue, leg, connected) = match event {
            Event::Trade { trade } => (
                trade.venue,
                if trade.market == MarketKind::Spot {
                    "spot"
                } else {
                    "perpetual"
                },
                true,
            ),
            Event::Feed {
                venue,
                market,
                status,
            } => (
                *venue,
                if *market == MarketKind::Spot {
                    "spot"
                } else {
                    "perpetual"
                },
                status == "subscribed",
            ),
            Event::OpenInterest { venue, .. } => (*venue, "open_interest", true),
            Event::Funding { venue, .. } => (*venue, "funding", true),
            Event::Minutes {
                feed_health: Some(feeds),
                ..
            } => {
                self.feed_health = feeds.iter().filter(|f| f.active()).cloned().collect();
                return;
            }
            _ => return,
        };
        if venue == Venue::Coinbase && leg != "spot" {
            return;
        }
        let venue = serde_json::to_value(venue).unwrap();
        let key = format!("{}:{leg}", venue.as_str().unwrap());
        if let Some(feed) = self.feed_health.iter_mut().find(|feed| feed.key == key) {
            if received >= feed.received_at_ms {
                feed.received_at_ms = received;
                feed.connected = connected;
            }
        } else {
            self.feed_health.push(FeedEvidence {
                key,
                received_at_ms: received,
                connected,
            });
        }
    }
    fn append(&mut self, event: Event, received_at_ms: u64) -> Result<()> {
        if self.bytes >= SEGMENT_BYTES {
            self.file.sync_all().map_err(|e| e.to_string())?;
            self.file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(
                    self.directory
                        .join(format!("{:020}.jsonl", self.sequence + 1)),
                )
                .map_err(|e| e.to_string())?;
            File::open(&self.directory)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
            self.bytes = 0;
        }
        let available = crate::domain::time::current_unix_time()
            .max(self.last_time)
            .max(received_at_ms);
        let mut record = Record {
            schema_version: JOURNAL_SCHEMA,
            symbol: self.symbol.clone(),
            sequence: self.sequence + 1,
            appended_at_ms: available,
            durable_at_ms: None,
            received_at_ms,
            event,
            previous_hash: self.last_hash.clone(),
            checksum: String::new(),
        };
        record.checksum = record.digest()?;
        self.observe(&record.event, received_at_ms);
        let mut bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > MAX_RECORD {
            return Err("journal record exceeds limit".into());
        }
        self.file.write_all(&bytes).map_err(|e| e.to_string())?;
        self.sequence = record.sequence;
        self.last_time = available;
        self.last_hash = record.checksum;
        self.bytes += bytes.len() as u64;
        Ok(())
    }
}
fn validate(record: &Record, symbol: &str, previous: Option<(u64, &str, u64)>) -> Result<()> {
    if ![1, JOURNAL_SCHEMA].contains(&record.schema_version)
        || matches!(&record.event, Event::Commit { through_sequence, through_hash, durable_at_ms }
            if through_sequence.checked_add(1) != Some(record.sequence) || through_hash != &record.previous_hash || *durable_at_ms > record.appended_at_ms
            || previous.is_some_and(|(_, _, time)| *durable_at_ms < time))
        || record.symbol != symbol
        || record.digest()? != record.checksum
        || previous.is_some_and(|(seq, hash, time)| {
            record.sequence != seq + 1
                || record.previous_hash != hash
                || record.appended_at_ms < time
        })
    {
        return Err("journal schema, identity, sequence or checksum mismatch".into());
    }
    Ok(())
}
pub fn segments(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<_> = std::fs::read_dir(directory)
        .map_err(|e| e.to_string())?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    paths.sort();
    Ok(paths)
}
/// Read a validated prefix. A concurrent writer's incomplete final line is never exposed.
pub fn visit(
    directory: &Path,
    symbol: &str,
    as_of_ms: u64,
    mut visitor: impl FnMut(Record) -> Result<()>,
) -> Result<()> {
    visit_range(directory, symbol, as_of_ms, 0, u64::MAX, &mut visitor)
}
pub fn visit_range(
    directory: &Path,
    symbol: &str,
    as_of_ms: u64,
    after: u64,
    through: u64,
    mut visitor: impl FnMut(Record) -> Result<()>,
) -> Result<()> {
    if through <= after {
        return Ok(());
    }
    let paths = segments(directory)?;
    let start = paths
        .iter()
        .rposition(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|s| s <= after.saturating_add(1))
        })
        .unwrap_or(0);
    let mut previous;
    let mut markers = Vec::new();
    for pass in 0..2 {
        let mut marker_index = 0;
        previous = if start == 0 {
            Some((0, String::new(), 0))
        } else {
            None
        };
        'segments: for (index, path) in paths.iter().enumerate().skip(start) {
            let mut reader = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
            loop {
                let mut bytes = Vec::new();
                let count = reader
                    .by_ref()
                    .take((MAX_RECORD + 1) as u64)
                    .read_until(b'\n', &mut bytes)
                    .map_err(|e| e.to_string())?;
                if count == 0 {
                    break;
                }
                if count > MAX_RECORD {
                    return Err("journal record exceeds limit".into());
                }
                if bytes.last() != Some(&b'\n') {
                    if index + 1 == paths.len() {
                        break;
                    }
                    return Err("incomplete sealed journal segment".into());
                }
                let record: Record = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                validate(
                    &record,
                    symbol,
                    previous
                        .as_ref()
                        .map(|(seq, hash, time)| (*seq, hash.as_str(), *time)),
                )?;
                let sequence = record.sequence;
                previous = Some((sequence, record.checksum.clone(), record.appended_at_ms));
                if pass == 0 {
                    if let Event::Commit { durable_at_ms, .. } = record.event {
                        if durable_at_ms > as_of_ms {
                            break 'segments;
                        }
                        markers.push((sequence, durable_at_ms));
                        if sequence >= through {
                            break 'segments;
                        }
                    }
                } else {
                    while markers
                        .get(marker_index)
                        .is_some_and(|(end, _)| sequence > *end)
                    {
                        marker_index += 1;
                    }
                    let Some((_, durable_at_ms)) = markers.get(marker_index) else {
                        return Ok(());
                    };
                    if sequence > after && sequence <= through {
                        let mut record = record;
                        record.durable_at_ms = Some(*durable_at_ms);
                        visitor(record)?;
                    }
                    if sequence >= through {
                        return Ok(());
                    }
                }
            }
            if pass == 0 && markers.last().is_some_and(|(end, _)| *end >= through) {
                break;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    #[tokio::test]
    async fn disk_write_and_sync_failures_never_acknowledge_or_advance() {
        for device in ["/dev/full", "/dev/null"] {
            let dir = tempfile::tempdir().unwrap();
            let mut writer = Writer::open(dir.path(), "BTCUSDT").unwrap();
            writer.file = OpenOptions::new().write(true).open(device).unwrap();
            let (tx, rx) = mpsc::channel(4);
            let (ack, completion) = oneshot::channel();
            let failed = Arc::new(AtomicBool::new(false));
            let committed = Arc::new(AtomicU64::new(0));
            let worker_failed = failed.clone();
            let worker_committed = committed.clone();
            let worker = thread::spawn(move || {
                run(
                    writer,
                    rx,
                    worker_failed,
                    worker_committed,
                    Arc::new(RwLock::new(CommitHead::default())),
                )
            });
            tx.send(Command::Append(
                Event::Feed {
                    venue: Venue::Okx,
                    market: MarketKind::Spot,
                    status: "gap".into(),
                },
                1,
                Some(ack),
            ))
            .await
            .unwrap();
            assert!(completion.await.unwrap().is_err());
            worker.join().unwrap();
            assert!(failed.load(Ordering::Acquire));
            assert_eq!(committed.load(Ordering::Acquire), 0);
            assert!(tx.send(Command::Flush(oneshot::channel().0)).await.is_err());
        }
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    fn input() -> Event {
        Event::Feed {
            venue: Venue::Okx,
            market: MarketKind::Spot,
            status: "gap".into(),
        }
    }
    fn read(root: &Path, at: u64) -> Vec<Record> {
        let mut records = Vec::new();
        visit(root, "BTCUSDT", at, |r| {
            records.push(r);
            Ok(())
        })
        .unwrap();
        records
    }
    #[test]
    fn availability_is_after_delayed_data_sync_and_requires_a_commit_marker() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = Writer::open(dir.path(), "BTCUSDT").unwrap();
        writer.append(input(), 1).unwrap();
        let appended = writer.last_time;
        assert!(read(dir.path(), u64::MAX).is_empty());
        let mut sync_finished = 0;
        writer
            .commit_with(|file| {
                std::thread::sleep(std::time::Duration::from_millis(25));
                file.sync_data()?;
                sync_finished = crate::domain::time::current_unix_time();
                Ok(())
            })
            .unwrap();
        assert!(writer.durable_at_ms >= sync_finished);
        assert!(writer.durable_at_ms > appended);
        assert!(read(dir.path(), appended).is_empty());
        let records = read(dir.path(), writer.durable_at_ms);
        assert_eq!(records.len(), 2);
        assert!(records
            .iter()
            .all(|r| r.durable_at_ms == Some(writer.durable_at_ms)));
        let mut slice = Vec::new();
        visit_range(dir.path(), "BTCUSDT", u64::MAX, 0, 1, |r| {
            slice.push(r);
            Ok(())
        })
        .unwrap();
        assert_eq!(slice.len(), 1);
        assert_eq!(slice[0].durable_at_ms, Some(writer.durable_at_ms));
    }
    #[test]
    fn recovery_certifies_unmarked_legacy_tail_only_at_recovery_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = Writer::open(dir.path(), "BTCUSDT").unwrap();
        writer.append(input(), 1).unwrap();
        writer.file.sync_all().unwrap();
        let before = writer.last_time;
        let path = segments(dir.path()).unwrap().remove(0);
        let mut legacy: Record = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        legacy.schema_version = 1;
        legacy.checksum = legacy.digest().unwrap();
        let mut value = serde_json::to_value(&legacy).unwrap();
        let at = value
            .as_object_mut()
            .unwrap()
            .remove("appended_at_ms")
            .unwrap();
        value["available_at_ms"] = at;
        let bytes = serde_json::to_string(&value).unwrap() + "\n";
        drop(writer);
        std::fs::write(&path, &bytes).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let restored = Writer::open(dir.path(), "BTCUSDT").unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(bytes.as_bytes()));
        assert!(restored.durable_at_ms > before);
        assert!(read(dir.path(), before).is_empty());
        assert_eq!(read(dir.path(), restored.durable_at_ms).len(), 2);
    }
}
