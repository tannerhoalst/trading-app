//! Confirmed reconciliation writes, executed exclusively by the raw-trade writer thread.
use super::StoredTrade;
use crate::error::{Result, TradingError};
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

/// Merge each hour atomically. A failed later hour leaves earlier hours readable and retryable.
/// Recheck the on-disk keys here, after earlier writer commands have drained, rather than using
/// a snapshot taken before the download. Existing rows are preserved, including duplicate rows.
pub(super) fn write_day(
    data_dir: &Path,
    day: NaiveDate,
    trades: Vec<StoredTrade>,
) -> Result<(usize, usize)> {
    let mut hours = BTreeMap::<String, Vec<StoredTrade>>::new();
    // Validate the entire batch before changing any files.
    for trade in trades {
        let time = i64::try_from(trade.timestamp)
            .ok()
            .and_then(DateTime::<Utc>::from_timestamp_millis)
            .filter(|time| time.date_naive() == day)
            .ok_or_else(|| {
                TradingError::InvalidTradeData(
                    "reconciliation trade is outside the requested day".into(),
                )
            })?;
        if trade.price == 0 || trade.quantity == 0 {
            return Err(TradingError::InvalidTradeData(
                "reconciliation trade has zero price or quantity".into(),
            ));
        }
        hours
            .entry(time.format("%H").to_string())
            .or_default()
            .push(trade);
    }
    let directory = data_dir.join(day.format("%Y-%m-%d").to_string());
    fs::create_dir_all(&directory)?;
    // Live files historically use receipt hour. Search the whole day so a late trade in a
    // neighboring hour is not inserted again under its exchange timestamp.
    let mut existing = HashSet::new();
    for entry in fs::read_dir(&directory)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
        {
            let file = File::open(path)?;
            for line in BufReader::new(&file).lines() {
                let line = line?;
                if !line.is_empty() {
                    existing.insert(key(&serde_json::from_str::<StoredTrade>(&line)?));
                }
            }
            file.sync_all()?;
        }
    }
    let mut inserted = 0;
    let mut added_bytes = 0;
    for (hour, mut trades) in hours {
        trades.retain(|trade| existing.insert(key(trade)));
        if trades.is_empty() {
            continue;
        }
        trades.sort_unstable_by_key(|trade| trade.timestamp);
        let path = directory.join(format!("trades_{hour}.jsonl"));
        let temporary = path.with_extension("jsonl.reconcile.tmp");
        let result = (|| -> Result<(usize, usize)> {
            let mut output = BufWriter::new(File::create(&temporary)?);
            match File::open(&path) {
                Ok(file) => {
                    for line in BufReader::new(file).lines() {
                        let line = line?;
                        if line.is_empty() {
                            continue;
                        }
                        writeln!(output, "{line}")?;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            let mut count = 0;
            let mut bytes = 0;
            for trade in trades {
                let line = serde_json::to_string(&trade)?;
                writeln!(output, "{line}")?;
                count += 1;
                bytes += line.len() + 1;
            }
            output.flush()?;
            // Reconciliation confirms persistence regardless of the live flush frequency/settings.
            output.get_ref().sync_all()?;
            drop(output);
            fs::rename(&temporary, &path)?;
            sync_directory(&directory)?;
            Ok((count, bytes))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        let (count, bytes) = result?;
        inserted += count;
        added_bytes += bytes;
    }
    // Also persist a newly created day directory before acknowledging the batch.
    sync_directory(&directory)?;
    sync_directory(data_dir)?;
    Ok((inserted, added_bytes))
}

fn key(trade: &StoredTrade) -> (u64, u64, u64, bool) {
    (
        trade.timestamp,
        trade.price,
        trade.quantity,
        trade.is_buyer_maker,
    )
}

fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
