//! Emit the observable best bid/ask once per durable receipt, after applying the entire batch.
use super::{Engine, Input, SCALE, STALE_MS};
use crate::orderbook::journal;
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
};

fn decimal(value: i64) -> String {
    let raw = format!("{}.{:08}", value / SCALE, value % SCALE);
    raw.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub fn quote(
    engine: &Engine,
    receipt: &journal::Receipt,
    available: u64,
    now: u64,
) -> Option<Value> {
    best_quote(
        engine,
        format!("book:{}:{}", receipt.segment, receipt.offset),
        available,
        now,
    )
}

fn best_quote(engine: &Engine, id: String, available: u64, now: u64) -> Option<Value> {
    if !engine.synchronized
        || engine.exchange_ms > available
        || available > now
        || now - engine.exchange_ms > STALE_MS
    {
        return None;
    }
    let ((bp, bq), (ap, aq)) = engine.top()?;
    Some(json!({"id":id,"type":"market","symbol":"BTCUSDT",
        "venue":"binance","available_at_ms":available,"exchange_at_ms":engine.exchange_ms,
        "bids":[[decimal(bp),decimal(bq)]],"asks":[[decimal(ap),decimal(aq)]],"liquidity":"observed_best_bid_ask"}))
}

/// Freeze the full 30-second window exactly at a study cutoff. A receipt at the
/// cutoff is included, so finalize only when the next receipt is strictly later.
#[derive(Default)]
pub(crate) struct ScheduledBook {
    pub(crate) cutoff: Option<u64>,
    pub(crate) observation: Option<Value>,
}
impl ScheduledBook {
    pub(crate) fn before(
        &mut self,
        next: u64,
        engine: &Engine,
        receipt: Option<&journal::Receipt>,
    ) -> bool {
        let Some(cutoff) = next.checked_sub(1).and_then(crate::features::last_slot) else {
            return false;
        };
        if self.cutoff.is_some_and(|previous| previous >= cutoff) {
            return false;
        }
        self.cutoff = Some(cutoff);
        self.observation = receipt.and_then(|r| decision_book(engine, r, cutoff));
        true
    }
}
fn decision_book(engine: &Engine, receipt: &journal::Receipt, cutoff: u64) -> Option<Value> {
    if receipt.durable_available_at_ms > cutoff
        || cutoff - receipt.durable_available_at_ms > STALE_MS
    {
        return None;
    }
    let mut point = book_features(engine, cutoff)?;
    point["receipt_sha256"] = json!(receipt.sha256);
    point["capture_id"] = json!(receipt.capture_id);
    point["durable_available_at_ms"] = json!(receipt.durable_available_at_ms);
    Some(point)
}
fn book_features(engine: &Engine, cutoff: u64) -> Option<Value> {
    let features = engine.features(cutoff);
    if !features.synchronized {
        return None;
    }
    let ((bid, _), (ask, _)) = engine.top()?;
    let spread_bps = 20_000.0 * (ask - bid) as f64 / (ask as f64 + bid as f64);
    let ofi = features
        .windows
        .iter()
        .find(|w| w.milliseconds == 30_000)?
        .normalized_ofi;
    Some(
        json!({"as_of_ms":cutoff,"symbol":"BTCUSDT","venue":"binance","market":"perpetual",
        "input_received_ms":features.input_received_ms,
        "exchange_at_ms":features.exchange_ms,"spread_bps":spread_bps,"normalized_ofi_30s":ofi}),
    )
}

/// A consecutive provider hour resumes the prior native sequence. Availability
/// rounds up to the next millisecond so a sub-ms update cannot cross a cutoff.
pub(crate) fn archive_hour(
    path: &Path,
    sha: &str,
    start: u64,
    output: &Path,
    checkpoint: &Path,
) -> Result<u64, String> {
    let end = start.checked_add(3_600_000).ok_or("invalid hour")?;
    let mut out = std::io::BufWriter::new(fs::File::create_new(output).map_err(|e| e.to_string())?);
    let mut write = |v: Value| writeln!(out, "{v}").map_err(|e| e.to_string());
    let resume = match fs::File::open(checkpoint) {
        Ok(f) => Some(
            serde_json::from_reader::<_, (u64, Engine, Option<u64>, Option<u64>)>(BufReader::new(
                f,
            ))
            .map_err(|e| e.to_string())?,
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let (_, mut engine, mut previous, mut last_id) =
        resume.filter(|s| s.0 == start).unwrap_or_default();
    let mut ordinal = 0u64;
    let mut regressed = 0u64;
    let mut scheduled = crate::features::last_slot(start);
    crate::orderbook::archive::read_parquet(path, |mut input| {
        let at = input.received_ns.div_ceil(1_000_000);
        if !(start..end).contains(&(input.received_ns / 1_000_000)) {
            return Ok(());
        }
        if let Some(watermark) = previous.filter(|&t| t > at) {
            // A backward clock cannot supply a point-in-time quote. End the
            // segment at its last known time and require another native snapshot.
            if engine.synchronized {
                write(
                    json!({"type":"disconnect","id":format!("archive:{sha}:clock:{ordinal}"),"available_at_ms":watermark}),
                )?;
            }
            engine = Engine::default();
            last_id = None;
            regressed += 1;
            return Ok(());
        }
        input.usable_after_ns = Some(at * 1_000_000);
        let slot = crate::features::last_slot(at.saturating_sub(1));
        if slot != scheduled {
            scheduled = slot;
            if let Some(cutoff) = slot {
                if let Some(mut point) = book_features(&engine, cutoff) {
                    point["source_sha256"] = json!(sha);
                    point["provider_received_at_ms"] = json!(previous);
                    point["availability_mode"] = json!("provider_capture_simulation");
                    write(
                        json!({"type":"book_features","available_at_ms":cutoff,"decision_book":point}),
                    )?;
                }
            }
        }
        ordinal += 1;
        let id = format!("archive:{sha}:{ordinal}");
        let stale = previous.is_none_or(|t| at - t > STALE_MS);
        let (quote, gap) = archive_quote(&mut engine, &input, id.clone(), stale);
        if gap || (last_id.is_some() && quote.is_none()) {
            write(json!({"type":"disconnect","id":format!("{id}:gap"),"available_at_ms":at}))?;
            last_id = None;
        }
        if let Some(q) = quote {
            if engine.id != last_id {
                write(q)?;
            }
            last_id = engine.id;
        }
        previous = Some(at);
        Ok(())
    })?;
    out.flush().map_err(|e| e.to_string())?;
    engine.minutes.clear();
    crate::orderbook::archive::atomic_json(checkpoint, &(end, engine, previous, last_id))?;
    Ok(regressed)
}

fn archive_quote(
    engine: &mut Engine,
    input: &Input,
    id: String,
    stale: bool,
) -> (Option<Value>, bool) {
    if stale {
        *engine = Engine::default();
    }
    let valid = engine.apply(input).is_ok() && engine.synchronized;
    // The engine keeps synchronization for a snapshot only when its native
    // ID and every bid and ask match. Providers repeat those at file boundaries.
    let gap = stale || (matches!(input.event, super::Event::Snapshot { .. }) && !valid);
    let quote = valid
        .then(|| best_quote(engine, id, input.time(), input.time()))
        .flatten();
    (quote, gap)
}

struct Projection {
    out: std::io::BufWriter<fs::File>,
    digest: ring::digest::Context,
    count: u64,
    scheduled: ScheduledBook,
    range: std::ops::RangeInclusive<u64>,
}
impl Projection {
    fn emit(&mut self, value: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        self.out.write_all(&bytes).map_err(|e| e.to_string())?;
        self.digest.update(&bytes);
        self.count += 1;
        Ok(())
    }
    fn before(
        &mut self,
        next: u64,
        engine: &Engine,
        previous: Option<&journal::Receipt>,
    ) -> Result<(), String> {
        let bound = previous.map_or(next, |r| {
            next.min(r.durable_available_at_ms.saturating_add(STALE_MS + 1))
        });
        if self.scheduled.before(bound, engine, previous) {
            if let (Some(at), Some(book)) = (self.scheduled.cutoff, &self.scheduled.observation) {
                if self.range.contains(&at) {
                    self.emit(
                        json!({"type":"book_features","available_at_ms":at,"decision_book":book}),
                    )?;
                }
            }
        }
        Ok(())
    }
}

pub fn export(dir: &Path, from: u64, to: u64, file: &Path) -> Result<Value, String> {
    let receipts = dir.join("receipts.jsonl");
    let open = || {
        fs::File::open(&receipts)
            .map(BufReader::new)
            .map_err(|e| e.to_string())
    };
    // A new capture resets the book. Older capture frames cannot affect this interval.
    let mut first_capture = None;
    let mut start_cursor = None;
    let cursor = |r: &journal::Receipt| {
        (
            r.segment.clone(),
            r.offset,
            r.sha256.clone(),
            r.capture_id.clone(),
        )
    };
    for line in open()?.lines() {
        let r: journal::Receipt =
            serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if r.durable_available_at_ms >= from {
            break;
        }
        first_capture = Some(r.capture_id);
    }
    let mut started = first_capture.is_none();
    let mut writer = Projection {
        out: std::io::BufWriter::new(fs::File::create_new(file).map_err(|e| e.to_string())?),
        digest: ring::digest::Context::new(&ring::digest::SHA256),
        count: 0,
        scheduled: ScheduledBook::default(),
        range: from..=to,
    };
    let mut engine = Engine::default();
    let mut capture = String::new();
    let mut available = 0;
    let mut last_quote = None;
    let mut last_receipt = None;
    let mut end_cursor = None;
    let mut first_receipt = None;
    let mut observed_until = 0;
    let mut ends = std::collections::HashMap::new();
    for line in open()?.lines() {
        let receipt: journal::Receipt =
            serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        available = available.max(receipt.durable_available_at_ms);
        first_receipt.get_or_insert(available);
        observed_until = available.min(to);
        if available > to {
            break;
        }
        end_cursor = Some(cursor(&receipt));
        if available <= from {
            start_cursor.clone_from(&end_cursor);
        }
        if receipt.artifact_sha256 != crate::orderbook::artifact() {
            return Err("incompatible book replay artifact".into());
        }
        let end = ends.entry(receipt.segment.clone()).or_insert(0);
        if *end != receipt.offset {
            return Err("noncontiguous book receipts".into());
        }
        *end = receipt
            .offset
            .checked_add(receipt.length)
            .ok_or("book receipt overflow")?;
        started |= first_capture.as_ref() == Some(&receipt.capture_id);
        if !started {
            continue;
        }
        writer.before(available, &engine, last_receipt.as_ref())?;
        let frame = journal::read_frame(dir, &receipt)?;
        let reset = capture != receipt.capture_id;
        if reset {
            if !receipt.capture_id.bytes().all(|b| b.is_ascii_digit())
                || receipt.capture_id.is_empty()
            {
                return Err("invalid book capture id".into());
            }
            let meta: Value = serde_json::from_slice(
                &fs::read(
                    dir.join("captures")
                        .join(format!("{}.json", receipt.capture_id)),
                )
                .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if meta["symbol"] != "BTCUSDT"
                || meta["venue"] != "binance"
                || meta["market"] != "perpetual"
                || meta["artifact_sha256"] != receipt.artifact_sha256
            {
                return Err("book capture identity mismatch".into());
            }
            engine = Engine::default();
            capture.clone_from(&receipt.capture_id);
        }
        let mut gap = reset;
        for event in frame {
            available = available.max(Input::time(&event));
            if engine.apply(&event).is_err() || !engine.synchronized {
                gap = true
            }
        }
        if available > to {
            break;
        }
        let quote = quote(&engine, &receipt, available, available);
        let id = format!("book:{}:{}", receipt.segment, receipt.offset);
        if (gap || quote.is_none()) && last_quote.is_some() {
            if available >= from {
                writer.emit(json!({"id":format!("{id}:gap"),"type":"disconnect","available_at_ms":available}),
                )?
            }
            last_quote = None;
        }
        if let Some(event) = quote {
            if engine.id != last_quote && available >= from {
                writer.emit(event)?;
            }
            last_quote = engine.id;
        }
        last_receipt = Some(receipt);
    }
    writer.before(
        available.min(to.saturating_add(1)),
        &engine,
        last_receipt.as_ref(),
    )?;
    writer
        .out
        .flush()
        .and_then(|()| writer.out.get_ref().sync_all())
        .map_err(|e| e.to_string())?;
    let hash: String = writer
        .digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(
        json!({"sha256":hash,"records":writer.count,"projection_sha256":journal::hash(include_bytes!("execution.rs")),
            "start_cursor":start_cursor,"end_cursor":end_cursor,"observed_from_ms":first_receipt.map(|t|t.max(from)), "observed_to_ms":observed_until}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orderbook::engine::Event;

    #[test]
    fn identical_hourly_snapshot_preserves_labels_but_changed_depth_or_staleness_breaks_them() {
        let snapshot = |time, id, size| Input {
            received_ns: time * 1_000_000u64,
            usable_after_ns: None,
            exchange_ms: time,
            transaction_ms: None,
            event: Event::Snapshot {
                id,
                bids: vec![(100 * SCALE, size)],
                asks: vec![(101 * SCALE, SCALE)],
            },
        };
        let mut e = Engine::default();
        e.apply(&snapshot(1100, 10, SCALE)).unwrap();
        let mut update = snapshot(1200, 11, SCALE);
        update.event = Event::Update {
            first: 11,
            last: 11,
            previous: 10,
            bids: vec![],
            asks: vec![],
        };
        e.apply(&update).unwrap();
        let repeated = snapshot(1201, 11, SCALE);
        let (quote, gap) = archive_quote(&mut e, &repeated, "repeat".into(), false);
        assert!(quote.is_some() && !gap);
        for (message, stale) in [
            (snapshot(1201, 12, SCALE), false),
            (snapshot(1201, 11, 2 * SCALE), false),
            (repeated, true),
        ] {
            let (quote, gap) = archive_quote(&mut e.clone(), &message, "reset".into(), stale);
            assert!(quote.is_none() && gap);
        }
    }
}
