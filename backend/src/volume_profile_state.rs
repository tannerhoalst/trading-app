//! Compact, atomic persistence for the futures volume-at-price profile.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Result, TradingError};
use crate::math::volume_profile::VolumeProfileSnapshot;

pub const VOLUME_PROFILE_STATE_FILE: &str = "volume_profile.v1.json";

#[must_use]
pub fn checkpoint_path(data_dir: &Path) -> PathBuf {
    data_dir.join(VOLUME_PROFILE_STATE_FILE)
}

pub fn load(path: &Path) -> Result<Option<VolumeProfileSnapshot>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(TradingError::SerializationError),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(TradingError::StorageError(error)),
    }
}

pub fn save(path: &Path, snapshot: &VolumeProfileSnapshot) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        TradingError::ConfigError("volume-profile checkpoint path has no parent".to_string())
    })?;
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(snapshot)?;
    let mut file = File::create(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::volume_profile::VolumeProfile;
    use chrono::NaiveTime;

    #[test]
    fn checkpoint_round_trip_restores_exact_bins() {
        let directory = tempfile::tempdir().unwrap();
        let path = checkpoint_path(directory.path());
        let mut profile =
            VolumeProfile::new(50.0, 70.0, NaiveTime::from_hms_opt(13, 30, 0).unwrap());
        assert!(profile.observe(64_200.0, 2.0, 1_704_117_600_000));
        profile.mark_session_backfill_complete();
        save(&path, &profile.snapshot()).unwrap();

        let snapshot = load(&path).unwrap().unwrap();
        let mut restored =
            VolumeProfile::new(50.0, 70.0, NaiveTime::from_hms_opt(13, 30, 0).unwrap());
        assert!(restored.restore_snapshot(snapshot));
        assert_eq!(restored.snapshot(), profile.snapshot());
    }
}
