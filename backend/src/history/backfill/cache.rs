use super::*;
pub(super) fn cache_path(directory: &Path, hour: u64, source: usize) -> PathBuf {
    directory.join(format!("{hour}-{source}.json"))
}
pub(super) fn read_cache(path: &Path, hour: u64, source: usize, unit: f64) -> Option<FileSummary> {
    if std::fs::metadata(path).ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let summary: FileSummary = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    // v4 retains intraminute price/OI samples for premium averages. Trade and
    // liquidation summaries remain reusable. OKX mark files have no index prices.
    let spec = sources().get(source).copied()?;
    let compatible = summary.version == CACHE_VERSION
        || ((1..CACHE_VERSION).contains(&summary.version)
            && (summary.version >= 2 || spec.kind != Kind::Trades)
            && spec.kind != Kind::Oi
            && (spec.kind != Kind::Funding || spec.venue == 2));
    (compatible && summary.hour == hour && summary.source == source && summary.unit == unit)
        .then_some(summary)
}
pub(super) fn save_cache(path: &Path, summary: &FileSummary) -> Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec(summary).map_err(|e| e.to_string())?;
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary).map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}

pub(super) fn cached_contract_size(directory: &Path, now: u64) -> Option<f64> {
    let spec_index = sources()
        .iter()
        .position(|s| s.venue == 2 && s.kind == Kind::Oi)?;
    for entry in std::fs::read_dir(directory).ok()?.flatten() {
        let name = entry.file_name();
        let Some((hour, source)) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.split_once('-'))
        else {
            continue;
        };
        if source.parse::<usize>().ok() != Some(spec_index) {
            continue;
        }
        let Some(hour) = hour
            .parse::<u64>()
            .ok()
            .filter(|h| *h <= now && now - *h <= BACKFILL_WINDOW + HOUR)
        else {
            continue;
        };
        if entry.metadata().ok()?.len() > 4 * 1024 * 1024 {
            continue;
        }
        let Some(summary) = std::fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<FileSummary>(&bytes).ok())
        else {
            continue;
        };
        if (1..=CACHE_VERSION).contains(&summary.version)
            && summary.hour == hour
            && summary.source == spec_index
            && summary.unit.is_finite()
            && summary.unit > 0.0
            && summary.unit <= 100_000_000.0
        {
            return Some(summary.unit);
        }
    }
    None
}

/// Disk scanning and deserialization run on the blocking pool, away from live collectors.
pub(super) fn read_available(
    directory: &Path,
    start: u64,
    end: u64,
    unit: f64,
    existing: &BTreeSet<(u64, usize)>,
) -> BTreeMap<(u64, usize), FileSummary> {
    if let Ok(entries) = std::fs::read_dir(directory) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .and_then(|name| name.split('-').next())
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|hour| hour < start)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let mut loaded = BTreeMap::new();
    for hour in (start..end).step_by(HOUR as usize) {
        for (index, spec) in sources().iter().enumerate() {
            if existing.contains(&(hour, index)) {
                continue;
            }
            if let Some(summary) = read_cache(
                &cache_path(directory, hour, index),
                hour,
                index,
                spec.unit(unit),
            ) {
                loaded.insert((hour, index), summary);
            }
        }
    }
    loaded
}
