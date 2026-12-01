//! Gzip-framed event log. Receipts name durable byte prefixes; unacknowledged tails are discarded.
use super::engine::{Input, Result, SCHEMA};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
const MAX_FRAME: usize = 32 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub schema: u32,
    pub artifact_sha256: String,
    pub capture_id: String,
    pub segment: String,
    pub offset: u64,
    pub length: u64,
    pub sha256: String,
    pub input_cutoff_ns: String,
    pub durable_available_at_ms: u64,
}
pub fn hash(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub struct Journal {
    dir: PathBuf,
    receipts: File,
    _lock: File,
    capture_id: String,
}
impl Journal {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("writer.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("book journal already owned: {e}"))?;
        let receipt_path = dir.join("receipts.jsonl");
        let mut receipts = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(receipt_path)
            .map_err(|e| e.to_string())?;
        let mut valid_bytes = 0;
        let mut ends = std::collections::BTreeMap::new();
        let mut final_receipts = std::collections::BTreeMap::new();
        let mut reader = BufReader::new(receipts.try_clone().map_err(|e| e.to_string())?);
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if !line.ends_with('\n') {
                break;
            }
            let r: Receipt =
                serde_json::from_str(&line).map_err(|e| format!("corrupt receipt: {e}"))?;
            check_receipt(&r)?;
            if r.offset != *ends.get(&r.segment).unwrap_or(&0) {
                return Err("noncontiguous book receipt".into());
            }
            // Recovery audits each segment boundary; full replay verifies every frame.
            // Older immutable prefixes need not be decompressed at every startup.
            final_receipts.insert(r.segment.clone(), r.clone());
            ends.insert(r.segment.clone(), r.offset + r.length);
            valid_bytes += n as u64;
        }
        for receipt in final_receipts.values() {
            read_frame(dir, receipt)?;
        }
        receipts.set_len(valid_bytes).map_err(|e| e.to_string())?;
        receipts.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".book.gz") {
                let file = OpenOptions::new()
                    .write(true)
                    .open(entry.path())
                    .map_err(|e| e.to_string())?;
                file.set_len(*ends.get(&name).unwrap_or(&0))
                    .map_err(|e| e.to_string())?;
                file.sync_all().map_err(|e| e.to_string())?;
            }
        }
        receipts.sync_all().map_err(|e| e.to_string())?;
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            dir: dir.into(),
            receipts,
            _lock: lock,
            capture_id: "unspecified".into(),
        })
    }
    pub fn set_capture(&mut self, metadata: &serde_json::Value) -> Result<()> {
        self.capture_id = super::now_ns().to_string();
        super::archive::atomic_json(
            &self
                .dir
                .join("captures")
                .join(format!("{}.json", self.capture_id)),
            metadata,
        )
    }
    pub fn append(&mut self, inputs: &[Input]) -> Result<Receipt> {
        if inputs.is_empty() {
            return Err("empty book batch".into());
        }
        let bytes = serde_json::to_vec(inputs).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_FRAME {
            return Err("book batch too large".into());
        }
        let mut compressor = GzEncoder::new(Vec::new(), Compression::fast());
        compressor.write_all(&bytes).map_err(|e| e.to_string())?;
        let compressed = compressor.finish().map_err(|e| e.to_string())?;
        let segment = format!("{:016}.book.gz", super::now_ms() / 3_600_000);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(&segment))
            .map_err(|e| e.to_string())?;
        let offset = file.metadata().map_err(|e| e.to_string())?.len();
        file.write_all(&compressed)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        File::open(&self.dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        let r = Receipt {
            schema: SCHEMA,
            artifact_sha256: super::artifact().into(),
            capture_id: self.capture_id.clone(),
            segment,
            offset,
            length: compressed.len() as u64,
            sha256: hash(&compressed),
            input_cutoff_ns: inputs
                .iter()
                .map(|e| e.received_ns)
                .max()
                .unwrap()
                .to_string(),
            durable_available_at_ms: super::now_ms(),
        };
        serde_json::to_writer(&mut self.receipts, &r).map_err(|e| e.to_string())?;
        self.receipts
            .write_all(b"\n")
            .and_then(|_| self.receipts.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(r)
    }
}
fn check_receipt(r: &Receipt) -> Result<()> {
    if r.schema != SCHEMA
        || !r.segment.ends_with(".book.gz")
        || r.segment.contains(['/', '\\'])
        || r.length > MAX_FRAME as u64
        || r.offset.checked_add(r.length).is_none()
    {
        return Err("invalid book receipt".into());
    }
    Ok(())
}
pub(super) fn read_frame(dir: &Path, r: &Receipt) -> Result<Vec<Input>> {
    check_receipt(r)?;
    let mut file = File::open(dir.join(&r.segment)).map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(r.offset))
        .map_err(|e| e.to_string())?;
    let mut compressed = vec![0; r.length as usize];
    file.read_exact(&mut compressed)
        .map_err(|e| e.to_string())?;
    if hash(&compressed) != r.sha256 {
        return Err("book segment checksum mismatch".into());
    }
    let mut bytes = Vec::new();
    GzDecoder::new(compressed.as_slice())
        .take((MAX_FRAME + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FRAME {
        return Err("oversized book frame".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}
pub fn replay(dir: &Path, visit: impl FnMut(&Receipt, Input) -> Result<()>) -> Result<()> {
    replay_after(dir, None, visit)
}
pub fn replay_after(
    dir: &Path,
    after: Option<&Receipt>,
    visit: impl FnMut(&Receipt, Input) -> Result<()>,
) -> Result<()> {
    replay_prefix(dir, after, None, visit)
}
pub fn replay_through(
    dir: &Path,
    through: &str,
    visit: impl FnMut(&Receipt, Input) -> Result<()>,
) -> Result<()> {
    replay_prefix(dir, None, Some(through), visit)
}
fn replay_prefix(
    dir: &Path,
    after: Option<&Receipt>,
    through: Option<&str>,
    mut visit: impl FnMut(&Receipt, Input) -> Result<()>,
) -> Result<()> {
    let mut admitted = after.is_none();
    let path = dir.join("receipts.jsonl");
    if !path.exists() {
        if through.is_some() || after.is_some() {
            return Err("book journal does not exist".into());
        }
        return Ok(());
    }
    let reader = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
    for line in reader.lines() {
        let r: Receipt =
            serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if !admitted {
            if after.is_some_and(|a| {
                a.segment == r.segment && a.offset == r.offset && a.sha256 == r.sha256
            }) {
                admitted = true;
            }
            continue;
        }
        if r.artifact_sha256 != super::artifact() {
            return Err("book journal requires its pinned engine artifact for replay".into());
        }
        for event in read_frame(dir, &r)? {
            visit(&r, event)?;
        }
        if through
            .is_some_and(|target| target == format!("{}:{}:{}", r.segment, r.offset, r.sha256))
        {
            return Ok(());
        }
    }
    if !admitted {
        return Err("checkpoint receipt is not in the book journal".into());
    }
    if through.is_some() {
        return Err("requested receipt prefix was not found".into());
    }
    Ok(())
}
