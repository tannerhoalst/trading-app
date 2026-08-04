//! Durable lifecycle state for cumulative dashboard metrics.

use crate::error::{Result, TradingError};
use crate::math::trades::FlowMetricCheckpoint;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FLOW_METRIC_STATE_FILE: &str = "flow_metrics.v2.json";

#[must_use]
pub fn checkpoint_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FLOW_METRIC_STATE_FILE)
}

pub fn load(path: &Path) -> Result<Option<FlowMetricCheckpoint>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(TradingError::SerializationError),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(TradingError::StorageError(error)),
    }
}

/// Write the checkpoint through a sibling temporary file so a power loss cannot leave partial JSON.
pub fn save(path: &Path, checkpoint: &FlowMetricCheckpoint) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        TradingError::ConfigError("metric checkpoint path has no parent".to_string())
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
    use crate::math::trades::EnhancedCandlestickBuilder;

    #[test]
    fn checkpoint_file_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = checkpoint_path(directory.path());
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let now = 1_704_121_200_000;
        let _ = builder.process_liquidation(100.0, true, now);
        let checkpoint = builder.flow_metric_checkpoint(now + 1);

        save(&path, &checkpoint).unwrap();
        let loaded = load(&path).unwrap().unwrap();
        assert_eq!(loaded.session_start_ms, checkpoint.session_start_ms);
        assert_eq!(loaded.cumulative_buy_liquidations, 100.0);
    }
}
