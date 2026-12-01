//! Explicit immutable imports: preserve provider message grouping, native sequence IDs and file order.
use super::{
    engine::{decimal, Engine, Event, Input, Minute, Result, SCHEMA},
    journal, Hub,
};
use parquet::{
    file::reader::{FileReader, SerializedFileReader},
    record::Field,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().ok_or("missing parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temporary = path.with_extension(format!("tmp-{}", super::now_ns()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, value).map_err(|e| e.to_string())?;
    file.write_all(b"\n")
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    fs::rename(&temporary, path).map_err(|e| e.to_string())?;
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
#[derive(Serialize, Deserialize)]
struct Dataset {
    schema: u32,
    version: String,
    artifact_sha256: String,
    imported_at_ms: u64,
    sources: Vec<Source>,
    minutes: Vec<Minute>,
    messages: u64,
    gaps: u64,
    duplicates: u64,
    clock: String,
}
#[derive(Serialize, Deserialize)]
struct Source {
    path: String,
    sha256: String,
    bytes: u64,
}
fn fingerprint(path: &Path) -> Result<Source> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let bytes = file.metadata().map_err(|e| e.to_string())?.len();
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(Source {
        path: path.to_string_lossy().into(),
        sha256: digest
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        bytes,
    })
}
pub(super) fn load_selected(hub: &Hub) -> Result<()> {
    let selected = hub.dir.join("selected-dataset.json");
    if !selected.exists() {
        return Ok(());
    }
    let version: String =
        serde_json::from_reader(File::open(&selected).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if version.len() != 64 || !version.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("invalid dataset identity".into());
    }
    let dataset: Dataset = serde_json::from_reader(
        File::open(hub.dir.join("datasets").join(format!("{version}.json")))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if dataset.schema != SCHEMA
        || dataset.version != version
        || dataset.artifact_sha256 != super::artifact()
    {
        return Err("book dataset version mismatch".into());
    }
    let mut state = hub.state.lock().unwrap();
    for row in dataset.minutes {
        if row.time >= super::now_ms().saturating_sub(super::engine::RETENTION_MS)
            && state
                .engine
                .minutes
                .get(&row.time)
                .is_none_or(|live| display_quality(&row) >= display_quality(live))
        {
            state.sources.insert(row.time, version.clone());
            state.engine.minutes.insert(row.time, row);
        }
    }
    state.dataset = Some(version);
    Ok(())
}
fn display_quality(row: &Minute) -> (bool, u64, bool) {
    (
        row.coverage_ms[0] == 60_000 && row.resets == 0,
        row.coverage_ms[0],
        row.resets == 0,
    )
}

fn field_text(field: &Field) -> Result<String> {
    match field {
        Field::Str(v) => Ok(v.clone()),
        Field::Long(v) => Ok(v.to_string()),
        Field::ULong(v) => Ok(v.to_string()),
        Field::Int(v) => Ok(v.to_string()),
        Field::Null => Ok(String::new()),
        _ => Err("archive column must be integer or exact decimal string".into()),
    }
}
/// Do not sort by event time or process a level row as an OFI event.
pub fn read_parquet(path: &Path, mut visit: impl FnMut(Input) -> Result<()>) -> Result<u64> {
    let reader = SerializedFileReader::new(File::open(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut pending: Option<(Vec<String>, Input)> = None;
    let mut messages = 0;
    for row in reader.get_row_iter(None).map_err(|e| e.to_string())? {
        let row = row.map_err(|e| e.to_string())?;
        let columns: BTreeMap<_, _> = row
            .get_column_iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect();
        let text = |key: &str| -> Result<String> {
            field_text(
                columns
                    .get(key)
                    .ok_or_else(|| format!("missing archive column {key}"))?,
            )
        };
        let integer = |key: &str| -> Result<u64> {
            text(key)?
                .parse()
                .map_err(|_| format!("invalid archive {key}"))
        };
        if text("symbol")? != "BTCUSDT" {
            return Err("archive symbol mismatch".into());
        }
        let kind = text("event_type")?;
        let received_ns = integer("received_time")?;
        if received_ns < 1_000_000_000_000_000_000 {
            return Err("expected nanosecond capture timestamps".into());
        }
        let key = vec![
            text("received_time")?,
            kind.clone(),
            text("event_time")?,
            text("first_update_id")?,
            text("final_update_id")?,
            text("prev_final_update_id")?,
            text("last_update_id")?,
        ];
        if pending
            .as_ref()
            .is_some_and(|(previous, _)| *previous != key)
        {
            visit(pending.take().unwrap().1)?;
            messages += 1;
        }
        if pending.is_none() {
            let event = match kind.as_str() {
                "snapshot" => Event::Snapshot {
                    id: integer("last_update_id").or_else(|_| integer("final_update_id"))?,
                    bids: Vec::new(),
                    asks: Vec::new(),
                },
                "update" => Event::Update {
                    first: integer("first_update_id")?,
                    last: integer("final_update_id")?,
                    previous: integer("prev_final_update_id")?,
                    bids: Vec::new(),
                    asks: Vec::new(),
                },
                _ => return Err(format!("unsupported archive event {kind}")),
            };
            pending = Some((
                key,
                Input {
                    received_ns,
                    usable_after_ns: None,
                    exchange_ms: integer("event_time")?,
                    transaction_ms: integer("transaction_time").ok(),
                    event,
                },
            ));
        }
        let event = &mut pending.as_mut().unwrap().1.event;
        let side = text("side")?;
        if side == "noop" {
            continue;
        }
        let level = (decimal(&text("price")?)?, decimal(&text("quantity")?)?);
        let (bids, asks) = match event {
            Event::Snapshot { bids, asks, .. } | Event::Update { bids, asks, .. } => (bids, asks),
            _ => unreachable!(),
        };
        match side.as_str() {
            "bid" => bids.push(level),
            "ask" => asks.push(level),
            _ => return Err("invalid archive side".into()),
        }
        if bids.len() + asks.len() > 100_000 {
            return Err("archive message exceeds level limit".into());
        }
    }
    if let Some((_, input)) = pending {
        visit(input)?;
        messages += 1;
    }
    Ok(messages)
}
fn study_hour(args: &[String]) -> Result<()> {
    let start = args[1].parse::<u64>().map_err(|_| "invalid UTC hour")?;
    if start % 3_600_000 != 0 {
        return Err("unaligned UTC hour".into());
    }
    let path = Path::new(&args[2]);
    let meta: serde_json::Value = serde_json::from_reader(
        File::open(path.with_extension("source.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let date = chrono::DateTime::from_timestamp_millis(
        i64::try_from(start).map_err(|_| "invalid UTC hour")?,
    )
    .ok_or("invalid UTC hour")?;
    let key = format!(
        "binance_futures/{}/BTCUSDT_orderbook.parquet",
        date.format("%Y-%m-%d/%H")
    );
    let file = fingerprint(path)?;
    if meta["provider"] != "CryptoHFTData"
        || meta["key"] != key
        || meta["sha256"] != file.sha256
        || meta["bytes"] != file.bytes
    {
        return Err("archive source identity or checksum mismatch".into());
    }
    let clock_regressions = super::engine::execution::archive_hour(
        path,
        &file.sha256,
        start,
        Path::new(&args[3]),
        Path::new(&args[5]),
    )?;
    atomic_json(
        Path::new(&args[4]),
        &serde_json::json!({"hour_ms":start,"dropped_clock_regressions":clock_regressions,"key":key,"sha256":file.sha256,"book_artifact_sha256":super::artifact(),"projection_sha256":journal::hash(include_bytes!("engine/execution.rs"))}),
    )
}
pub fn cli(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("study-hour") if args.len() == 6 => study_hour(args),
        Some("import") if args.len() >= 3 => import(Path::new(&args[1]), &args[2..]),
        Some("replay") if args.len() == 3 => replay_live(Path::new(&args[1]), Path::new(&args[2])),
        Some("replay-at") if args.len() == 5 => replay_at(Path::new(&args[1]), &args[2], args[3].parse().map_err(|_| "invalid decision time")?, Path::new(&args[4])),
        Some("replay-archive") if args.len() >= 3 => replay_archive(Path::new(&args[1]), &args[2..]),
        _ => Err("usage: backend orderbook import DATA_DIR/orderbook INPUT.parquet [NEXT.parquet ...] | replay DATA_DIR/orderbook/live OUTPUT.jsonl | replay-archive OUTPUT.jsonl INPUT.parquet [NEXT.parquet ...]".into()),
    }
}
fn import(root: &Path, paths: &[String]) -> Result<()> {
    let mut engine = Engine::default();
    let mut messages = 0;
    let mut last = 0;
    let started = std::time::Instant::now();
    let sources = paths
        .iter()
        .map(|path| fingerprint(Path::new(path)))
        .collect::<Result<Vec<_>>>()?;
    let version = journal::hash(
        &serde_json::to_vec(&(
            SCHEMA,
            super::artifact(),
            sources.iter().map(|s| &s.sha256).collect::<Vec<_>>(),
        ))
        .map_err(|e| e.to_string())?,
    );
    // Keep original bytes under content identities. A provider correction cannot overwrite them.
    let archives = root.join("archives");
    fs::create_dir_all(&archives).map_err(|e| e.to_string())?;
    for source in &sources {
        let destination = archives.join(format!("{}.parquet", source.sha256));
        if !destination.exists() {
            let temporary = destination.with_extension(format!("partial-{}", super::now_ns()));
            fs::copy(&source.path, &temporary).map_err(|e| e.to_string())?;
            if fingerprint(&temporary)?.sha256 != source.sha256 {
                return Err("archive changed during import".into());
            }
            File::open(&temporary)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
            fs::rename(temporary, &destination).map_err(|e| e.to_string())?;
        } else if fingerprint(&destination)?.sha256 != source.sha256 {
            return Err("stored archive checksum mismatch".into());
        }
        messages += read_parquet(&destination, |input| {
            if input.time() < last {
                return Err("archive capture time moved backwards: supply consecutive files in capture order".into());
            }
            last = input.time();
            if let Err(error) = engine.apply(&input) {
                if error != "exchange sequence gap" && error != "crossed, empty or exhausted book" {
                    return Err(error);
                }
            }
            Ok(())
        })?;
    }
    File::open(&archives)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    if messages == 0 || engine.minutes.is_empty() {
        return Err("archive contains no usable book observations".into());
    }
    let chart = super::engine::bars(&engine.minutes, 60_000, last, 0);
    let complete = chart.iter().filter(|r| r.complete).count();
    let band_complete: Vec<usize> = (0..4)
        .map(|i| {
            chart
                .iter()
                .filter(|r| !r.provisional && r.coverage[i] >= 1.0)
                .count()
        })
        .collect();
    let dataset = Dataset {
        schema: SCHEMA,
        version: version.clone(),
        artifact_sha256: super::artifact().into(),
        imported_at_ms: super::now_ms(),
        sources,
        minutes: engine.minutes.into_values().collect(),
        messages,
        gaps: engine.gaps,
        duplicates: engine.duplicates,
        clock: "provider_receive_time; imported_at is actual local availability".into(),
    };
    let destination = root.join("datasets").join(format!("{version}.json"));
    if !destination.exists() {
        atomic_json(&destination, &dataset)?;
    }
    atomic_json(&root.join("selected-dataset.json"), &version)?;
    println!(
        "{}",
        serde_json::json!({"version":version,"artifact_sha256":super::artifact(),"messages":messages,"gaps_or_resets":dataset.gaps,"duplicates":dataset.duplicates,
        "minutes":dataset.minutes.len(),"complete_minutes":complete,"band_complete_minutes":band_complete,"bytes":dataset.sources.iter().map(|s|s.bytes).sum::<u64>(),
        "elapsed_seconds":started.elapsed().as_secs_f64(),"path":destination,"activate":"restart collector to load this immutable chart dataset"})
    );
    Ok(())
}
fn replay_live(directory: &Path, output: &Path) -> Result<()> {
    let mut engine = Engine::default();
    let mut rows = 0;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    journal::replay(directory, |receipt, input| {
        let _ = engine.apply(&input);
        serde_json::to_writer(&mut file,&serde_json::json!({"receipt":receipt,"input":input,"features":engine.features(input.time())})).map_err(|e|e.to_string())?;
        file.write_all(b"\n").map_err(|e| e.to_string())?;
        rows += 1;
        Ok(())
    })?;
    file.sync_all().map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({"replayed_messages":rows,"output":output,"schema":SCHEMA})
    );
    Ok(())
}
fn replay_archive(output: &Path, paths: &[String]) -> Result<()> {
    let mut engine = Engine::default();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    let mut rows = 0;
    let mut last = 0;
    let imported_at_ms = super::now_ms();
    for path in paths {
        let source = fingerprint(Path::new(path))?;
        rows += read_parquet(Path::new(path), |input| {
            if input.time() < last {
                return Err("archive capture order moved backwards".into());
            }
            last = input.time();
            let _ = engine.apply(&input);
            serde_json::to_writer(&mut file,&serde_json::json!({"artifact_sha256":super::artifact(),"source_sha256":source.sha256,"local_imported_at_ms":imported_at_ms,
                "availability_mode":"provider_capture_simulation","input":input,"features":engine.features(input.time())})).map_err(|e|e.to_string())?;
            file.write_all(b"\n").map_err(|e| e.to_string())?;
            Ok(())
        })?;
    }
    file.sync_all().map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({"replayed_messages":rows,"output":output,"schema":SCHEMA})
    );
    Ok(())
}

/// Reconstruct exactly one captured input prefix at its original decision time.
fn replay_at(directory: &Path, receipt_hash: &str, at_ms: u64, output: &Path) -> Result<()> {
    let mut engine = Engine::default();
    let mut target = None;
    journal::replay_through(directory, receipt_hash, |receipt, input| {
        target = Some(receipt.clone());
        let _ = engine.apply(&input);
        Ok(())
    })?;
    let receipt = target.ok_or("decision receipt not found")?;
    if at_ms < receipt.durable_available_at_ms {
        return Err("decision time predates durable input availability".into());
    }
    atomic_json(
        output,
        &serde_json::json!({"artifact_sha256":super::artifact(),"receipt":receipt,"decision_at_ms":at_ms,"features":engine.features(at_ms)}),
    )
}
