//! Append-only persistence for completed active-indicator minute rows.

use crate::domain::TotalData;
use crate::error::{Result, TradingError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

pub const MINUTE_ROW_SCHEMA_VERSION: u16 = 8;

#[derive(Debug, Deserialize, Serialize)]
struct PersistedMinuteRow {
    schema_version: u16,
    session_start_ms: u64,
    saved_at_ms: u64,
    row: TotalData,
}

#[must_use]
pub fn minute_rows_path(data_dir: &Path, session_start_ms: u64) -> PathBuf {
    data_dir.join(format!(
        "minute_metrics.v{}.{}.jsonl",
        MINUTE_ROW_SCHEMA_VERSION, session_start_ms
    ))
}

pub fn append(path: &Path, session_start_ms: u64, saved_at_ms: u64, row: &TotalData) -> Result<()> {
    append_batch(
        path,
        session_start_ms,
        saved_at_ms,
        std::slice::from_ref(row),
    )
}

/// One durable append per bounded batch, including revisions of older minutes.
pub fn append_batch(
    path: &Path,
    session_start_ms: u64,
    saved_at_ms: u64,
    rows: &[TotalData],
) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| TradingError::ConfigError("minute-row path has no parent".to_string()))?;
    fs::create_dir_all(parent)?;
    let mut bytes = Vec::new();
    for row in rows {
        let envelope = PersistedMinuteRow {
            schema_version: MINUTE_ROW_SCHEMA_VERSION,
            session_start_ms,
            saved_at_ms,
            row: row.clone(),
        };
        serde_json::to_writer(&mut bytes, &envelope)?;
        bytes.push(b'\n');
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&bytes)?;
    file.sync_data()?;
    Ok(())
}

pub fn load(path: &Path, session_start_ms: u64) -> Result<Vec<TotalData>> {
    let file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(TradingError::StorageError(error)),
    };
    let mut rows = BTreeMap::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let envelope: PersistedMinuteRow = match serde_json::from_str(&line) {
            Ok(envelope) => envelope,
            Err(error) => {
                tracing::warn!(%error, "ignored malformed persisted minute row");
                continue;
            }
        };
        if envelope.schema_version != MINUTE_ROW_SCHEMA_VERSION
            || envelope.session_start_ms != session_start_ms
            || !valid_row(&envelope.row)
        {
            continue;
        }
        let mut row = envelope.row;
        // Legacy completeness was inferred from adjacent buckets, not feed coverage.
        if let Some(delta) = &mut row.trade_delta {
            delta.complete &=
                delta.coverage_mask == crate::domain::Venue::TRADE_MASK && delta.finalized;
        }
        // Old extrema may combine totals from different venue sets. Keep the saved file intact,
        // but do not restore OI that cannot be verified as the same six-venue aggregate.
        if !row
            .open_interest_ohlc
            .is_some_and(|candle| candle.coverage_complete)
        {
            row.open_interest = 0.0;
            row.open_interest_ohlc = None;
            row.provenance.open_interest = crate::domain::MetricSource::Unavailable;
        }
        if row.provenance.funding == crate::domain::MetricSource::Unavailable
            && row.funding.funding_rate.is_some()
            && matches!(
                row.provenance.candle,
                crate::domain::MetricSource::LiveStream
                    | crate::domain::MetricSource::PersistedLive
            )
        {
            row.provenance.funding = crate::domain::MetricSource::PersistedLive;
        }
        row.provenance.mark_persisted();
        rows.insert(row.candle_open_time_secs, row);
    }
    Ok(rows.into_values().collect())
}

#[must_use]
pub fn merge(remote: Vec<TotalData>, persisted: Vec<TotalData>) -> Vec<TotalData> {
    let mut history = super::minute_buffer::MinuteHistory::new();
    history.replace_all(persisted);
    history.merge_prices(remote);
    history.get_all_data()
}

fn valid_row(row: &TotalData) -> bool {
    let Some(time_ms) = row.candle_open_time_secs.checked_mul(1_000) else {
        return false;
    };
    time_ms > 0
        && row.candle.open.is_finite()
        && row.candle.high.is_finite()
        && row.candle.low.is_finite()
        && row.candle.close.is_finite()
        && row.candle.open > 0.0
        && row.candle.low > 0.0
        && row.candle.high >= row.candle.open.max(row.candle.close)
        && row.candle.low <= row.candle.open.min(row.candle.close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Candle, DataProvenance, MetricSource};

    fn row(time: u64, close: f64) -> TotalData {
        TotalData {
            perp_bands: None,
            candle_checked_at_ms: 0,
            revisions: Default::default(),
            candle_open_time_secs: time,
            current_time_ms: time * 1_000,
            candle: Candle {
                open: close,
                high: close,
                low: close,
                close,
                volume: 1.0,
            },
            open_interest: 1.0,
            open_interest_ohlc: None,
            trade_delta: None,
            cumulative_perp_volume_delta: 2.0,
            cumulative_spot_volume_delta: 3.0,
            funding: Default::default(),
            provenance: DataProvenance {
                funding: MetricSource::Unavailable,
                candle: MetricSource::LiveStream,
                open_interest: MetricSource::LiveStream,
                perp_cvd: MetricSource::LiveStream,
                spot_cvd: MetricSource::LiveStream,
            },
        }
    }

    #[test]
    fn retired_band_fields_do_not_prevent_restoring_saved_minutes() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let mut legacy = serde_json::to_value(row(session / 1_000, 100.0)).unwrap();
        legacy["bands"] = serde_json::json!({"vwap": 99.0, "std": 2.0});
        legacy["band_moment"] = serde_json::json!({
            "weight": 10.0, "weighted_price": 990.0,
            "weighted_squared": 98_010.0, "multiplier": 2.5
        });
        legacy["provenance"]["bands"] = serde_json::json!("live_stream");
        let envelope = serde_json::json!({
            "schema_version": MINUTE_ROW_SCHEMA_VERSION,
            "session_start_ms": session, "saved_at_ms": session + 60_000, "row": legacy
        });
        fs::write(&path, format!("{envelope}\n")).unwrap();
        let restored = load(&path, session).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].candle.close, 100.0);
        assert_eq!(restored[0].cumulative_perp_volume_delta, 2.0);
        assert_eq!(restored[0].provenance.candle, MetricSource::PersistedLive);
        let encoded = serde_json::to_value(&restored[0]).unwrap();
        assert!(encoded.get("bands").is_none());
        assert!(encoded.get("band_moment").is_none());
        assert!(encoded["provenance"].get("bands").is_none());
    }

    #[test]
    fn candle_deltas_round_trip_and_legacy_rows_remain_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let mut saved = row(session / 1_000, 100.0);
        saved.trade_delta = Some(crate::domain::TradeDelta {
            coverage_mask: crate::domain::Venue::TRADE_MASK,
            finalized: true,
            perp: -125.0,
            spot: 50.0,
            trade_count: Some(12),
            perp_volume: Some(200.0),
            spot_volume: Some(100.0),
            complete: true,
        });
        append(&path, session, session + 60_000, &saved).unwrap();
        let delta = load(&path, session).unwrap()[0].trade_delta.unwrap();
        assert_eq!(delta.perp, -125.0);
        assert_eq!(delta.spot, 50.0);
        assert_eq!(delta.trade_count, Some(12));
        assert_eq!(delta.perp_volume, Some(200.0));
        assert_eq!(delta.spot_volume, Some(100.0));
        assert!(delta.complete);
        let mut legacy = serde_json::to_value(saved).unwrap();
        legacy["trade_delta"]
            .as_object_mut()
            .unwrap()
            .remove("perp_volume");
        legacy["trade_delta"]
            .as_object_mut()
            .unwrap()
            .remove("spot_volume");
        let restored: TotalData = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(restored.trade_delta.unwrap().perp_volume, None);
        assert_eq!(restored.trade_delta.unwrap().spot_volume, None);
        legacy["trade_delta"]
            .as_object_mut()
            .unwrap()
            .remove("trade_count");
        assert_eq!(
            serde_json::from_value::<TotalData>(legacy.clone())
                .unwrap()
                .trade_delta
                .unwrap()
                .trade_count,
            None
        );
        legacy.as_object_mut().unwrap().remove("trade_delta");
        assert!(serde_json::from_value::<TotalData>(legacy)
            .unwrap()
            .trade_delta
            .is_none());
    }

    #[test]
    fn excludes_rows_from_the_previous_exchange_universe() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let old = PersistedMinuteRow {
            schema_version: 5,
            session_start_ms: session,
            saved_at_ms: session + 1,
            row: row(session / 1_000, 101.0),
        };
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(load(&path, session).unwrap().is_empty());
    }

    #[test]
    fn append_load_and_merge_prefer_persisted_live_rows() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let live = row(session / 1_000, 101.0);
        append(&path, session, session + 1, &live).unwrap();
        let loaded = load(&path, session).unwrap();
        assert_eq!(loaded[0].provenance.candle, MetricSource::PersistedLive);
        let merged = merge(vec![row(session / 1_000, 100.0)], loaded);
        assert_eq!(merged[0].candle.close, 101.0);
    }
    #[test]
    fn legacy_oi_extremes_are_not_restored_or_rewritten() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let mut old = serde_json::to_value(row(session / 1_000, 101.0)).unwrap();
        old["open_interest"] = serde_json::json!(200_000.0);
        old["open_interest_ohlc"] =
            serde_json::json!({"open":200000.0,"high":200010.0,"low":150000.0,"close":200000.0});
        let old: TotalData = serde_json::from_value(old).unwrap();
        assert!(!old.open_interest_ohlc.unwrap().coverage_complete);
        append(&path, session, session + 1, &old).unwrap();
        let before = fs::read(&path).unwrap();
        let loaded = load(&path, session).unwrap();
        assert_eq!(loaded[0].open_interest_ohlc, None);
        assert_eq!(loaded[0].open_interest, 0.0);
        assert_eq!(
            loaded[0].provenance.open_interest,
            MetricSource::Unavailable
        );
        assert_eq!(loaded[0].candle.close, 101.0);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn old_minute_rows_remain_readable_and_derivative_corrections_survive_restart() {
        let directory = tempfile::tempdir().unwrap();
        let session = 1_704_117_600_000;
        let path = minute_rows_path(directory.path(), session);
        let mut live = row(session / 1_000, 101.0);
        let mut old = serde_json::to_value(&live).unwrap();
        old.as_object_mut().unwrap().remove("derivatives");
        old.as_object_mut().unwrap().remove("open_interest_ohlc");
        // Removed fields in existing history remain readable but are never emitted again.
        old["premium"] =
            serde_json::json!({"basis_bps": -5.0, "perp_price": 99.95, "spot_price": 100.0});
        old["provenance"]["premium"] = serde_json::json!("persisted_live");
        old["derivatives"] = serde_json::json!({"premium_index": 0.01, "liquidations": 12.0});
        let decoded: TotalData = serde_json::from_value(old).unwrap();
        let serialized = serde_json::to_value(&decoded).unwrap();
        assert!(serialized.get("premium").is_none());
        assert!(serialized["provenance"].get("premium").is_none());
        assert_eq!(decoded.funding.funding_rate, None);
        assert_eq!(
            serialized["derivatives"],
            serde_json::json!({"funding_rate": null, "funding_venues": 0})
        );
        assert_eq!(decoded.open_interest_ohlc, None);
        append(&path, session, session + 1, &live).unwrap();
        live.open_interest_ohlc = Some(crate::domain::OpenInterestOhlc {
            coverage_complete: true,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.0,
        });
        live.funding.funding_rate = Some(-0.0001);
        live.funding.funding_venues = 3;
        append(&path, session, session + 2, &live).unwrap();
        let loaded = load(&path, session).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].funding, live.funding);
        assert_eq!(loaded[0].open_interest_ohlc, live.open_interest_ohlc);
    }
}
