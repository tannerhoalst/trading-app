use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Validation {
    pub checked_at_ms: u64,
    pub revision: u64,
    pub fingerprint: String,
    pub reconciled: bool,
}

impl FileSummary {
    pub(super) fn revision(&self) -> (u64, String) {
        (
            self.validation.revision,
            self.validation.fingerprint.clone(),
        )
    }

    pub(super) fn fill_empty_trade_minutes(&mut self) {
        for minute in (self.hour..self.hour + HOUR).step_by(MINUTE as usize) {
            self.minutes
                .entry(minute)
                .or_default()
                .trade_count
                .get_or_insert(0);
        }
    }

    pub(super) fn confirmed_empty(&self) -> bool {
        self.observations == 0
            && self.minutes.len() == 60
            && self
                .minutes
                .values()
                .all(|m| !m.incomplete_trades && m.volume == 0.0 && m.trade_count == Some(0))
    }

    pub(super) fn band_gaps(&self) -> usize {
        if self.observations == 0 && !self.confirmed_empty() {
            return 60;
        }
        (self.hour..self.hour + HOUR)
            .step_by(MINUTE as usize)
            .filter(|t| {
                self.minutes.get(t).map_or(!self.official(), |m| {
                    m.incomplete_trades
                        || (m.volume > 0.0
                            && m.candle.is_none()
                            && (m.price_range.is_none() || m.price.is_none()))
                })
            })
            .count()
    }

    pub(super) fn official(&self) -> bool {
        matches!(
            self.provider,
            Provider::BinanceRest
                | Provider::BybitArchive
                | Provider::OkxArchive
                | Provider::CoinbaseRest
                | Provider::KrakenRest
        )
    }

    pub(super) fn fingerprint(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&(
            self.hour,
            self.source,
            self.unit,
            self.provider,
            self.observations,
            &self.minutes,
        ))
        .map_err(|e| e.to_string())?;
        Ok(ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }

    /// Binance publishes one observation on each five-minute UTC boundary.
    pub(super) fn incomplete_binance_oi(&self) -> bool {
        let spec = sources()[self.source];
        spec.venue == Venue::Binance as usize
            && spec.kind == Kind::Oi
            && (self.hour..self.hour + HOUR)
                .step_by((5 * MINUTE) as usize)
                .any(|time| {
                    !self
                        .minutes
                        .get(&time)
                        .and_then(|m| m.oi)
                        .is_some_and(|s| s.time == time && s.value.is_finite() && s.value > 0.0)
                })
    }

    pub(super) fn due(&self, now: u64) -> bool {
        let spec = sources()[self.source];
        if self.incomplete_binance_oi()
            || (spec.hyperliquid_perp() && self.provider != Provider::HyperliquidCheckedArchive)
        {
            return true;
        }
        let interval = if self.official() {
            24 * HOUR
        } else if spec.has_official_trades() {
            HOUR
        } else {
            6 * HOUR
        };
        self.validation.checked_at_ms == 0
            || self.validation.checked_at_ms > now
            || now >= self.validation.checked_at_ms.saturating_add(interval)
    }

    /// Commit a validated replacement as one hour, never add its contributions.
    /// Rechecking identical content updates freshness without publishing a new revision.
    pub(super) fn revalidate(&mut self, old: Option<&Self>, now: u64) -> Result<bool> {
        if old.is_some_and(|old| old.official() && !self.official()) {
            return Err("preferred source unavailable; retaining the official cache".into());
        }
        if self.incomplete_binance_oi()
            && old.is_some_and(|previous| {
                previous.minutes.iter().any(|(time, m)| {
                    m.oi.is_some() && self.minutes.get(time).and_then(|m| m.oi).is_none()
                })
            })
        {
            return Err("Binance OI refresh would discard observed samples".into());
        }
        let fingerprint = self.fingerprint()?;
        let old_fingerprint = old.map(Self::fingerprint).transpose()?;
        let changed = old_fingerprint.as_ref() != Some(&fingerprint);
        self.version = CACHE_VERSION;
        self.validation = Validation {
            checked_at_ms: now,
            revision: old
                .map_or(0, |file| file.validation.revision)
                .saturating_add(u64::from(changed))
                .max(1),
            fingerprint,
            reconciled: self.official(),
        };
        Ok(changed)
    }
}
pub(super) fn cache_path(directory: &Path, hour: u64, source: usize) -> PathBuf {
    directory.join(format!("{hour}-{source}.json"))
}
pub(super) fn read_cache(path: &Path, hour: u64, source: usize, unit: f64) -> Option<FileSummary> {
    if std::fs::metadata(path).ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let summary: FileSummary = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let spec = sources().get(source).copied()?;
    // Keep the old source IDs and reuse summaries; obsolete fields are ignored by serde.
    let compatible = spec.kind != Kind::Retired
        && (1..=CACHE_VERSION).contains(&summary.version)
        && (summary.version >= 2 || spec.kind != Kind::Trades);
    let valid_minutes = summary.minutes.iter().all(|(&time, minute)| {
        time % MINUTE == 0
            && (hour..hour + HOUR).contains(&time)
            && minute.delta.is_finite()
            && minute.volume.is_finite()
            && minute.volume >= 0.0
            && minute.delta.abs() <= minute.volume + minute.volume.abs() * 1e-12
    });
    let fingerprint_valid = summary.validation.fingerprint.is_empty()
        || summary.fingerprint().ok().as_ref() == Some(&summary.validation.fingerprint);
    (compatible
        && summary.hour == hour
        && summary.source == source
        && summary.unit == unit
        && valid_minutes
        && fingerprint_valid)
        .then_some(summary)
}
/// Commit against the revision observed before the download. A collector and a finite
/// repair can discover the same hour concurrently; the loser adopts the durable winner.
pub(super) fn commit(
    path: &Path,
    mut file: FileSummary,
    expected: Option<(u64, String)>,
    refresh: bool,
) -> Result<(FileSummary, bool)> {
    let _lock = writer_lock(path)?;
    let old = read_cache(path, file.hour, file.source, file.unit);
    if let Some(current) = &old {
        if Some(current.revision()) != expected {
            return Ok((old.unwrap(), true));
        }
    }
    let changed = file.revalidate(old.as_ref(), Utc::now().timestamp_millis() as u64)?;
    if changed || refresh {
        save_cache(path, &file)?;
    }
    Ok((file, changed))
}

fn writer_lock(path: &Path) -> Result<std::fs::File> {
    let directory = path.parent().ok_or("missing archive directory")?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("writer.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    Ok(lock)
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

/// Remove only recognized hourly summaries that the chart can no longer load.
pub(super) fn prune(directory: &Path, now: u64) -> std::io::Result<usize> {
    let specs = sources();
    let mut removed = 0;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((hour, source)) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.split_once('-'))
            .and_then(|(h, s)| Some((h.parse::<u64>().ok()?, s.parse::<usize>().ok()?)))
        else {
            continue;
        };
        let Some(spec) = specs.get(source) else {
            continue;
        };
        if hour % HOUR == 0
            && name == format!("{hour}-{source}.json").as_str()
            && (spec.kind == Kind::Retired || hour < source_start(now, spec.kind))
            && entry.file_type()?.is_file()
        {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(removed)
}

/// Disk scanning and deserialization run on the blocking pool, away from live collectors.
pub(super) fn read_available(
    directory: &Path,
    start: u64,
    end: u64,
    unit: f64,
    existing: &BTreeSet<(u64, usize)>,
) -> BTreeMap<(u64, usize), FileSummary> {
    let mut loaded = BTreeMap::new();
    for hour in (start..end).step_by(HOUR as usize) {
        for (index, spec) in sources().iter().enumerate() {
            if spec.kind == Kind::Retired || existing.contains(&(hour, index)) {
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

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    fn file(provider: Provider) -> FileSummary {
        FileSummary {
            version: CACHE_VERSION,
            hour: 1_790_812_800_000,
            source: 5,
            unit: 1.0,
            minutes: BTreeMap::from([(
                1_790_812_800_000,
                Minute {
                    delta: 100.0,
                    volume: 100.0,
                    ..Default::default()
                },
            )]),
            observations: 1,
            provider,
            validation: Default::default(),
        }
    }
    #[test]
    fn competing_repair_adopts_the_committed_revision() {
        let dir = tempfile::tempdir().unwrap();
        let initial = file(Provider::CryptoHftData);
        let path = cache_path(dir.path(), initial.hour, initial.source);
        let (first, _) = commit(&path, initial, None, false).unwrap();
        let (winner, _) = commit(
            &path,
            file(Provider::BybitArchive),
            Some(first.revision()),
            true,
        )
        .unwrap();
        let (adopted, changed) =
            commit(&path, first.clone(), Some(first.revision()), false).unwrap();
        assert!(changed);
        assert_eq!(adopted.revision(), winner.revision());
        assert!(adopted.official());
    }
    #[test]
    fn fallback_upgrades_corrections_are_idempotent_and_official_data_cannot_downgrade() {
        let now = 1_790_812_800_000 + 48 * HOUR;
        let mut fallback = file(Provider::CryptoHftData);
        assert!(fallback.revalidate(None, now).unwrap());
        assert!(!fallback.validation.reconciled);
        assert!(!fallback.due(now + HOUR - 1));
        assert!(fallback.due(now + HOUR));
        let mut official = file(Provider::BybitArchive);
        assert!(official.revalidate(Some(&fallback), now + HOUR).unwrap());
        assert!(official.validation.reconciled);
        assert_eq!(official.validation.revision, 2);
        let mut repeated = official.clone();
        assert!(!repeated
            .revalidate(Some(&official), now + 2 * HOUR)
            .unwrap());
        assert_eq!(repeated.validation.revision, 2);
        assert_eq!(repeated.validation.checked_at_ms, now + 2 * HOUR);
        let mut corrected = official.clone();
        corrected.minutes.values_mut().next().unwrap().delta = -100.0;
        assert!(corrected
            .revalidate(Some(&official), now + 25 * HOUR)
            .unwrap());
        assert_eq!(corrected.validation.revision, 3);
        assert_ne!(
            corrected.validation.fingerprint,
            official.validation.fingerprint
        );
        assert!(fallback
            .revalidate(Some(&official), now + 25 * HOUR)
            .is_err());
        assert!(!official.due(now + 24 * HOUR));
        assert!(official.due(now + 25 * HOUR));
    }
    #[test]
    fn cache_fingerprints_survive_restart_and_detect_modified_content() {
        let directory = tempfile::tempdir().unwrap();
        let mut summary = file(Provider::BybitArchive);
        summary.minutes.values_mut().next().unwrap().price = Some(Timed {
            time: summary.hour,
            value: 9_982.555555555557,
        });
        summary.revalidate(None, summary.hour + 48 * HOUR).unwrap();
        let path = cache_path(directory.path(), summary.hour, summary.source);
        save_cache(&path, &summary).unwrap();
        let loaded = read_cache(&path, summary.hour, summary.source, 1.0).unwrap();
        assert_eq!(
            loaded.validation.fingerprint,
            summary.validation.fingerprint
        );
        assert_eq!(loaded.validation.revision, summary.validation.revision);
        assert!(!loaded.due(summary.validation.checked_at_ms));
        summary.minutes.values_mut().next().unwrap().delta = 0.0;
        save_cache(&path, &summary).unwrap();
        assert!(read_cache(&path, summary.hour, summary.source, 1.0).is_none());
    }
}
