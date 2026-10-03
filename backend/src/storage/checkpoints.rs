//! Durable state for the active cumulative indicators.

use crate::error::{Result, TradingError};
use crate::indicators::candles::IndicatorCheckpoint;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const INDICATOR_STATE_FILE: &str = "indicator_state.v4.json";

#[must_use]
pub fn checkpoint_path(data_dir: &Path) -> PathBuf {
    data_dir.join(INDICATOR_STATE_FILE)
}

pub fn load(path: &Path) -> Result<Option<IndicatorCheckpoint>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(TradingError::SerializationError),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(TradingError::StorageError(error)),
    }
}

pub fn save(path: &Path, checkpoint: &IndicatorCheckpoint) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        TradingError::ConfigError("indicator checkpoint path has no parent".to_string())
    })?;
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(checkpoint)?;
    let mut file = File::create(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::candles::{EnhancedCandlestickBuilder, TradeType};

    #[test]
    fn checkpoint_file_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = checkpoint_path(directory.path());
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let now = 1_704_121_200_000;
        let _ = builder.process_supplemental_trade(100.0, 1.0, true, now, TradeType::Spot);
        let checkpoint = builder.indicator_checkpoint(now + 1);
        save(&path, &checkpoint).unwrap();
        let loaded = load(&path).unwrap().unwrap();
        assert_eq!(loaded.session_start_ms, checkpoint.session_start_ms);
        assert_eq!(loaded.cumulative_spot_cvd, 100.0);
    }
}
