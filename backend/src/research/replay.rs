//! Immutable streaming export of validated durable journals for the offline trading laboratory.
use super::{as_of_range, feature_hash, immutable_file};
use crate::storage::{journal, minute_buffer::PRICE_HISTORY_MINUTES};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn records(
    directory: &Path,
    symbol: &str,
    from: u64,
    to: u64,
    start: (u64, &str),
    observed_until: u64,
    output: &Path,
) -> Result<serde_json::Value, String> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    let mut writer = std::io::BufWriter::new(file);
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut count = 0u64;
    let mut before = (start.0, start.1.to_owned());
    let mut end = before.clone();
    let mut first_durable = None;
    let mut last_written = 0;
    journal::visit_range(directory, symbol, to, start.0, u64::MAX, |record| {
        let durable = record.durable_at_ms.ok_or("missing durable boundary")?;
        first_durable.get_or_insert(durable);
        end = (record.sequence, record.checksum.clone());
        if durable <= from {
            before.clone_from(&end);
            return Ok(());
        }
        let mut bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        writer.write_all(&bytes).map_err(|e| e.to_string())?;
        digest.update(&bytes);
        count += 1;
        last_written = record.sequence;
        Ok(())
    })?;
    writer
        .flush()
        .and_then(|()| writer.get_ref().sync_all())
        .map_err(|e| e.to_string())?;
    let checksum: String = digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(
        json!({"sha256":checksum,"records":count,"through_sequence":last_written,
        "start_cursor":before, "end_cursor":end,
        "observed_from_ms": if before.0 > 0 {Some(from)} else {first_durable},
        "observed_to_ms": observed_until.min(to)}),
    )
}

/// Takes both writer locks. Use a stopped/restored root; never race an active collector.
pub fn export(
    root: &Path,
    symbol: &str,
    from: u64,
    to: u64,
    output: &Path,
) -> Result<PathBuf, String> {
    if symbol != "BTCUSDT" || to <= from || to - from > 31 * 86_400_000 {
        return Err("replay requires BTCUSDT and an interval of at most 31 days".into());
    }
    if !root.join("research/six-venues/events").is_dir()
        || !root.join("research/six-venues/minutes").is_dir()
    {
        return Err("replay source journals do not exist".into());
    }
    let events = journal::Journal::open(root.join("research/six-venues/events"), symbol)?;
    let minutes = journal::Journal::open(root.join("research/six-venues/minutes"), symbol)?;
    fs::create_dir_all(output).map_err(|e| e.to_string())?;
    let temporary = output.join(format!(
        ".replay-{}-{}",
        std::process::id(),
        crate::domain::time::current_unix_time()
    ));
    fs::create_dir(&temporary).map_err(|e| e.to_string())?;
    let result = (|| {
        let lower = (from / 60_000 * 60).saturating_sub((PRICE_HISTORY_MINUTES as u64 - 1) * 60);
        let seed = as_of_range(
            minutes.directory(),
            symbol,
            from,
            minutes.committed_sequence(),
            lower,
            from / 1000 + 1,
        )?;
        let seed_bytes = serde_json::to_vec(&seed).map_err(|e| e.to_string())?;
        immutable_file(&temporary.join("seed.json"), &seed_bytes)?;
        let mut files = BTreeMap::new();
        files.insert("seed.json", json!({"sha256":journal::hash(&seed_bytes)}));
        files.insert(
            "minutes.jsonl",
            records(
                minutes.directory(),
                symbol,
                from,
                to,
                (seed.through_sequence, &seed.journal_hash),
                minutes.committed_head().available_at_ms,
                &temporary.join("minutes.jsonl"),
            )?,
        );
        files.insert(
            "events.jsonl",
            records(
                events.directory(),
                symbol,
                from,
                to,
                (0, ""),
                events.committed_head().available_at_ms,
                &temporary.join("events.jsonl"),
            )?,
        );
        let book_dir = root.join("orderbook/live");
        let execution = if book_dir.join("receipts.jsonl").is_file() {
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(book_dir.join("writer.lock"))
                .map_err(|e| e.to_string())?;
            lock.try_lock_shared()
                .map_err(|e| format!("book journal already owned: {e}"))?;
            let file = "book.jsonl";
            files.insert(
                file,
                crate::orderbook::engine::execution::export(
                    &book_dir,
                    from,
                    to,
                    &temporary.join(file),
                )?,
            );
            "observed Binance best bid and ask; missing book intervals remain gaps"
        } else {
            "trade proxy; historical order book unavailable"
        };
        let manifest = json!({"schema_version":1,"symbol":symbol,"from_ms":from,"to_ms":to,
            "feature_schema_version":super::FEATURE_SCHEMA,"feature_artifact_sha256":feature_hash(),
            "files":files,"execution_data":execution,
            "availability":"validated durable commit boundary; feature publication latency must be modeled explicitly"});
        let bytes = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
        immutable_file(&temporary.join("manifest.json"), &bytes)?;
        fs::File::open(&temporary)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let destination = output.join(journal::hash(&bytes));
        if destination.exists() {
            if fs::read(destination.join("manifest.json")).map_err(|e| e.to_string())? != bytes {
                return Err("immutable replay manifest mismatch".into());
            }
            for name in manifest["files"].as_object().unwrap().keys() {
                // Verify existing content without loading trade tapes into memory.
                let mut file = fs::File::open(destination.join(name)).map_err(|e| e.to_string())?;
                let mut context = ring::digest::Context::new(&ring::digest::SHA256);
                let mut buffer = [0u8; 65536];
                loop {
                    let size =
                        std::io::Read::read(&mut file, &mut buffer).map_err(|e| e.to_string())?;
                    if size == 0 {
                        break;
                    }
                    context.update(&buffer[..size]);
                }
                let actual: String = context
                    .finish()
                    .as_ref()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if manifest["files"][name]["sha256"] != actual {
                    return Err("immutable replay content mismatch".into());
                }
            }
        } else {
            fs::rename(&temporary, &destination).map_err(|e| e.to_string())?;
            fs::File::open(output)
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
        }
        Ok(destination)
    })();
    if temporary.exists() {
        let _ = fs::remove_dir_all(&temporary);
    }
    result
}

pub fn cli(args: &[String]) -> Result<(), String> {
    if args.len() != 5 {
        return Err("usage: replay-bundle ROOT SYMBOL FROM_MS TO_MS OUTPUT".into());
    }
    let from = args[2].parse::<u64>().map_err(|e| e.to_string())?;
    let to = args[3].parse::<u64>().map_err(|e| e.to_string())?;
    println!(
        "{}",
        export(Path::new(&args[0]), &args[1], from, to, Path::new(&args[4]))?.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bundle_is_repeatable_validated_and_excludes_later_corrections() {
        let root = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        let research = crate::research::Research::open(root.path(), "BTCUSDT").unwrap();
        let now = crate::domain::time::current_unix_time() + 10000;
        let row = super::super::tests::row(100.);
        for (received, value) in [
            (now, row.clone()),
            (now + 1000, super::super::tests::row(999.)),
        ] {
            research
                .minutes
                .append_committed(
                    journal::Event::Minutes {
                        rows: vec![value],
                        raw_committed_through: 0,
                        reason: "fixture".into(),
                        feed_health: None,
                    },
                    received,
                )
                .await
                .unwrap();
        }
        assert!(
            export(root.path(), "BTCUSDT", now - 1, now + 500, output.path()).is_err(),
            "active collector lock must be respected"
        );
        drop(research);
        let first = export(root.path(), "BTCUSDT", now - 1, now + 500, output.path()).unwrap();
        assert_eq!(
            export(root.path(), "BTCUSDT", now - 1, now + 500, output.path()).unwrap(),
            first
        );
        let records = fs::read_to_string(first.join("minutes.jsonl")).unwrap();
        assert_eq!(records.lines().count(), 2);
        assert!(records.contains("100.0"));
        assert!(!records.contains("999.0"));
        let extended = export(
            root.path(),
            "BTCUSDT",
            now - 1,
            now + 1_000_000,
            output.path(),
        )
        .unwrap();
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let tape = output.path().join("tape");
        let compiled = std::process::Command::new("node")
            .current_dir(workspace)
            .args(["packages/trading-lab/cli.mjs", "compile", "--bundle"])
            .arg(&extended)
            .arg("--output")
            .arg(&tape)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let next = export(
            root.path(),
            "BTCUSDT",
            now + 500,
            now + 1_000_000,
            output.path(),
        )
        .unwrap();
        let joined = output.path().join("joined");
        let compile_pair = |a: &Path, b: &Path, target: &Path| {
            std::process::Command::new("node")
                .current_dir(workspace)
                .args(["packages/trading-lab/cli.mjs", "compile", "--bundle"])
                .arg(a)
                .arg("--bundle")
                .arg(b)
                .arg("--output")
                .arg(target)
                .output()
                .unwrap()
        };
        let result = compile_pair(&first, &next, &joined);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read(tape.join("tape.jsonl")).unwrap(),
            fs::read(joined.join("tape.jsonl")).unwrap()
        );
        let bad = output.path().join("bad");
        assert!(!compile_pair(&first, &extended, &bad).status.success());
        let next_manifest = next.join("manifest.json");
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&next_manifest).unwrap()).unwrap();
        json["files"]["events.jsonl"]["start_cursor"] = serde_json::json!([42, "different-chain"]);
        fs::write(next_manifest, serde_json::to_vec(&json).unwrap()).unwrap();
        assert!(!compile_pair(&first, &next, &bad).status.success());
        let run = output.path().join("paper");
        let replayed = std::process::Command::new("node")
            .current_dir(workspace)
            .args(["packages/trading-lab/cli.mjs", "replay", "--tape"])
            .arg(&tape)
            .arg("--output")
            .arg(&run)
            .output()
            .unwrap();
        assert!(
            replayed.status.success(),
            "{}",
            String::from_utf8_lossy(&replayed.stderr)
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(run.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["fills"], 0);
        assert!(
            report["blocked"].as_u64().unwrap() > 0,
            "missing historical coverage must block execution"
        );
        fs::write(first.join("minutes.jsonl"), b"corruption").unwrap();
        assert!(export(root.path(), "BTCUSDT", now - 1, now + 500, output.path()).is_err());
    }
}
