//! One serialized writer for periodic saves and the final post-shutdown checkpoint.
use super::market::MarketState;
use crate::{
    domain::time::{current_unix_time, UnixSeconds},
    error::{Result, TradingError},
    storage::{checkpoints, minutes},
};
use std::path::PathBuf;
use tokio::sync::Mutex;

pub(crate) struct Persistence {
    directory: PathBuf,
    candle_interval_secs: u64,
    cursor: Mutex<Option<u64>>,
}
impl Persistence {
    pub fn new(directory: PathBuf, candle_interval_secs: u64) -> Self {
        Self {
            directory,
            candle_interval_secs,
            cursor: Mutex::new(None),
        }
    }
    pub async fn save(&self, state: &MarketState) -> Result<()> {
        let mut cursor = self.cursor.lock().await;
        let now = current_unix_time();
        let rows = state.buffer.lock().await.completed_live_rows_after(
            *cursor,
            now,
            self.candle_interval_secs,
        );
        let builder = state.builder.lock().await;
        let checkpoint = builder.indicator_checkpoint(now);
        let rows = rows
            .into_iter()
            .map(|row| {
                (
                    builder.session_start_for(UnixSeconds(row.candle_open_time_secs).to_millis().0),
                    row,
                )
            })
            .collect::<Vec<_>>();
        drop(builder);
        let mut sessions = std::collections::BTreeMap::<u64, Vec<crate::domain::TotalData>>::new();
        for (session, row) in rows {
            sessions.entry(session).or_default().push(row);
        }
        for (session, rows) in sessions {
            for batch in rows.chunks(256) {
                let path = minutes::minute_rows_path(&self.directory, session);
                let saved = batch.to_vec();
                tokio::task::spawn_blocking(move || {
                    minutes::append_batch(&path, session, now, &saved)
                })
                .await
                .map_err(|e| TradingError::SystemError(e.to_string()))??;
                let mut buffer = state.buffer.lock().await;
                for row in batch {
                    *cursor = Some(cursor.unwrap_or(0).max(row.candle_open_time_secs));
                    buffer.mark_row_persisted(row);
                }
            }
        }
        if checkpoint.session_start_ms != 0 {
            let path = checkpoints::checkpoint_path(&self.directory);
            tokio::task::spawn_blocking(move || checkpoints::save(&path, &checkpoint))
                .await
                .map_err(|e| TradingError::SystemError(e.to_string()))??;
        }
        Ok(())
    }
}
