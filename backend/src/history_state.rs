//! Append-only persistence for completed live minute rows.

use crate::error::{Result, TradingError};
use crate::math::types::{MetricSource, TotalData};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

pub const MINUTE_ROW_SCHEMA_VERSION: u16 = 3;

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
    let parent = path
        .parent()
        .ok_or_else(|| TradingError::ConfigError("minute-row path has no parent".to_string()))?;
    fs::create_dir_all(parent)?;
    let envelope = PersistedMinuteRow {
        schema_version: MINUTE_ROW_SCHEMA_VERSION,
        session_start_ms,
        saved_at_ms,
        row: row.clone(),
    };
    let mut bytes = serde_json::to_vec(&envelope)?;
    bytes.push(b'\n');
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
        {
            continue;
        }
        let mut row = envelope.row;
        let row_time_ms = if row.candle_open_time < 1_000_000_000_000 {
            row.candle_open_time.saturating_mul(1000)
        } else {
            row.candle_open_time
        };
        if row_time_ms < session_start_ms {
            continue;
        }
        if !row.candle.open.is_finite()
            || !row.candle.high.is_finite()
            || !row.candle.low.is_finite()
            || !row.candle.close.is_finite()
            || row.candle.open <= 0.0
            || row.candle.low <= 0.0
            || row.candle.high < row.candle.open.max(row.candle.close)
            || row.candle.low > row.candle.open.min(row.candle.close)
        {
            tracing::warn!(
                time = row.candle_open_time,
                "ignored invalid persisted minute row"
            );
            continue;
        }

        // A valid USD-premium observation always contains both synchronized venue prices. Never
        // present a default zero or a legacy mark/index value as the new cross-venue metric.
        if matches!(
            row.provenance.premium,
            MetricSource::PremiumIndexHistory | MetricSource::MarkIndexLive
        ) || (row.provenance.premium.is_available()
            && (row.premium.perp_price <= 0.0 || row.premium.usd_spot_price <= 0.0))
        {
            row.premium = Default::default();
            row.provenance.premium = MetricSource::Unavailable;
        }
        row.provenance.mark_persisted();
        let _ = rows.insert(row.candle_open_time, row);
    }
    Ok(rows.into_values().collect())
}

/// Merge at field granularity: closed exchange klines remain authoritative for OHLC and flow,
/// while higher-frequency persisted OI and event-only live metrics enrich the same row.
#[must_use]
pub fn merge(remote: Vec<TotalData>, persisted: Vec<TotalData>) -> Vec<TotalData> {
    let mut rows = BTreeMap::new();
    for row in remote {
        let _ = rows.insert(row.candle_open_time, row);
    }
    for live in persisted {
        match rows.get_mut(&live.candle_open_time) {
            Some(remote) => merge_live_fields(remote, &live),
            None => {
                let _ = rows.insert(live.candle_open_time, live);
            }
        }
    }
    rows.into_values().collect()
}

fn merge_live_fields(remote: &mut TotalData, live: &TotalData) {
    if !remote.provenance.candle.is_available() {
        remote.candle = live.candle.clone();
        remote.provenance.candle = live.provenance.candle;
    }
    if !remote.provenance.bands.is_available() {
        remote.bands = live.bands.clone();
        remote.provenance.bands = live.provenance.bands;
    }
    if !remote.provenance.tape_speed.is_available() {
        remote.tape = live.tape.clone();
        remote.provenance.tape_speed = live.provenance.tape_speed;
    }
    if !remote.provenance.perp_imbalance.is_available() {
        remote.imbalance.perp_imbalance = live.imbalance.perp_imbalance;
        remote.imbalance.relative_perp_imbalance = live.imbalance.relative_perp_imbalance;
        remote.imbalance.perp_volume_delta = live.imbalance.perp_volume_delta;
        remote.imbalance.spot_volume_delta = live.imbalance.spot_volume_delta;
        remote.cumulative_perp_volume_delta = live.cumulative_perp_volume_delta;
        remote.cumulative_spot_volume_delta = live.cumulative_spot_volume_delta;
        remote.provenance.perp_imbalance = live.provenance.perp_imbalance;
    }
    if !remote.provenance.premium.is_available() {
        remote.premium = live.premium;
        remote.provenance.premium = live.provenance.premium;
    }
    if live.provenance.open_interest == MetricSource::PersistedLive {
        remote.imbalance.open_interest = live.imbalance.open_interest;
        remote.provenance.open_interest = MetricSource::PersistedLive;
    }
    if live.provenance.spot_pressure == MetricSource::PersistedLive {
        remote.spot_pressure = live.spot_pressure.clone();
        remote.provenance.spot_pressure = MetricSource::PersistedLive;
    }
    if live.provenance.book_balance == MetricSource::PersistedLive {
        remote.book_balance = live.book_balance.clone();
        remote.provenance.book_balance = MetricSource::PersistedLive;
    }
    if live.provenance.liquidation_delta == MetricSource::PersistedLive {
        remote.liquidations = live.liquidations.clone();
        remote.provenance.liquidation_delta = MetricSource::PersistedLive;
    }
    remote.price_only = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::types::{
        BookBalance, Candle, DataProvenance, DeviationBand, LiquidationDelta, PerpImbalance,
        SpotPressure, TapeSpeed, UsdPremium,
    };

    fn row(time: u64, close: f64) -> TotalData {
        TotalData {
            candle_open_time: time,
            current_time: time.saturating_mul(1000),
            candle: Candle {
                open: close,
                high: close,
                low: close,
                close,
                volume: 1.0,
                spot_close: close,
            },
            bands: DeviationBand {
                vwap: close,
                std: 0.0,
                outer_upper: close,
                outer_lower: close,
                inner_upper: close,
                inner_lower: close,
            },
            tape: TapeSpeed {
                number_of_trades: 1,
                relative_tape_speed: 0.0,
            },
            imbalance: PerpImbalance {
                perp_imbalance: 0.0,
                relative_perp_imbalance: 0.0,
                open_interest: 1.0,
                relative_open_interest: 0.0,
                perp_volume_delta: 0.0,
                spot_volume_delta: 0.0,
            },
            premium: UsdPremium::default(),
            spot_pressure: SpotPressure::default(),
            book_balance: BookBalance::default(),
            liquidations: LiquidationDelta::default(),
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            provenance: DataProvenance::live(),
            price_only: false,
        }
    }

    #[test]
    fn append_load_and_merge_prefer_persisted_live_rows() {
        let directory = tempfile::tempdir().unwrap();
        let session_start_ms = 1_704_121_200_000;
        let path = minute_rows_path(directory.path(), session_start_ms);
        let live = row(session_start_ms / 1000, 102.0);
        append(&path, session_start_ms, session_start_ms + 60_000, &live).unwrap();

        let loaded = load(&path, session_start_ms).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].candle.close, 102.0);

        let merged = merge(vec![row(session_start_ms / 1000, 100.0)], loaded);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].candle.close, 100.0);
        assert_eq!(
            merged[0].provenance.open_interest,
            MetricSource::PersistedLive
        );
    }

    #[test]
    fn legacy_ratio_premium_is_not_presented_as_zero_basis() {
        let directory = tempfile::tempdir().unwrap();
        let session_start_ms = 1_704_121_200_000;
        let path = minute_rows_path(directory.path(), session_start_ms);
        let mut legacy = row(session_start_ms / 1000, 100.0);
        legacy.provenance.premium = MetricSource::PairedKlines;

        let mut envelope = serde_json::to_value(PersistedMinuteRow {
            schema_version: MINUTE_ROW_SCHEMA_VERSION,
            session_start_ms,
            saved_at_ms: session_start_ms + 60_000,
            row: legacy,
        })
        .unwrap();
        envelope["row"]["premium"] =
            serde_json::json!({ "premium": 1.001, "relative_premium": 75.0 });
        fs::write(
            &path,
            format!("{}\n", serde_json::to_string(&envelope).unwrap()),
        )
        .unwrap();

        let loaded = load(&path, session_start_ms).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].provenance.premium, MetricSource::Unavailable);
        assert_eq!(loaded[0].premium.basis_bps, 0.0);
    }
}
