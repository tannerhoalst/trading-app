//! Restore local history before starting collectors; fetch remote prices independently.
use crate::{
    api::publish::broadcast_historical_snapshot,
    app::market::MarketContext,
    domain::time::{current_unix_time, UnixSeconds},
    domain::{DataProvenance, HistoricalMinute, MetricSource, TotalData},
    error::Result,
    storage::{minute_buffer::PRICE_HISTORY_MINUTES, minutes},
};
use std::sync::Arc;
const MINUTE: u64 = 60_000;
const WEEK: u64 = 7 * 24 * 60 * MINUTE;

pub(crate) async fn restore_local(ctx: &MarketContext) -> Result<usize> {
    let now = current_unix_time();
    let start = price_history_start(now);
    let first_session = ctx.state.builder.lock().await.session_start_for(start);
    let data_dir = ctx.state.storage.lock().await.data_dir();
    let rows = tokio::task::spawn_blocking(move || {
        let mut rows = Vec::new();
        let mut session = first_session;
        while session <= now {
            let path = minutes::minute_rows_path(&data_dir, session);
            match minutes::load(&path, session) {
                Ok(saved) => rows.extend(saved.into_iter().filter(|row| {
                    (start..=now).contains(&UnixSeconds(row.candle_open_time_secs).to_millis().0)
                })),
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "persisted history unavailable")
                }
            }
            session = session.saturating_add(WEEK);
        }
        rows.sort_by_key(|row| row.candle_open_time_secs);
        rows
    })
    .await
    .map_err(|e| crate::error::TradingError::SystemError(e.to_string()))?;
    let count = rows.len();
    ctx.state.builder.lock().await.seed_enriched_history(&rows);
    ctx.state.buffer.lock().await.replace_all(rows);
    Ok(count)
}

pub(crate) async fn fetch_remote(ctx: Arc<MarketContext>, pass: &super::scheduler::HistoryPass) {
    // Resolve the range when first viewed, not when the backend started.
    drop(pass.acquire().await);
    let now = current_unix_time();
    let end = now / MINUTE * MINUTE;
    let start = price_history_start(end);
    match crate::exchanges::binance::rest::fetch_futures_price_klines(
        &ctx,
        start,
        end.saturating_sub(1),
        pass,
    )
    .await
    {
        Ok(candles) => {
            let remote = price_rows(&candles, start);
            let mut buffer = ctx.state.buffer.lock().await;
            // Preserve every existing enriched row, including archives and late corrections.
            let merged = minutes::merge(remote, buffer.get_all_data());
            buffer.replace_all(merged);
            drop(buffer);
            if let Err(error) = broadcast_historical_snapshot(&ctx).await {
                tracing::warn!(%error, "could not publish remote price history");
            }
        }
        Err(error) => {
            tracing::warn!(%error, "remote prices unavailable; local history and live collection remain active")
        }
    }
}

fn price_history_start(now: u64) -> u64 {
    (now / MINUTE * MINUTE).saturating_sub(PRICE_HISTORY_MINUTES as u64 * MINUTE)
}

fn price_rows(futures: &[HistoricalMinute], output_start_ms: u64) -> Vec<TotalData> {
    futures
        .iter()
        .filter(|minute| minute.open_time_ms >= output_start_ms)
        .map(|minute| TotalData {
            candle_open_time_secs: minute.open_time_ms / 1_000,
            current_time_ms: minute.open_time_ms.saturating_add(59_999),
            candle: minute.candle.clone(),
            open_interest: 0.0,
            open_interest_ohlc: None,
            trade_delta: None,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            funding: Default::default(),
            provenance: DataProvenance {
                candle: MetricSource::FuturesKline,
                ..DataProvenance::default()
            },
        })
        .collect::<Vec<_>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_fetch_start_covers_full_5m_warmup_before_fourteen_displayed_days() {
        const FIVE_MINUTES: u64 = 5 * MINUTE;
        for minute_offset in 0..5 {
            let end = 1_800_000_000_000 + minute_offset * MINUTE;
            let displayed_start = (end - (14 * 24 * 60 - 1) * MINUTE) / FIVE_MINUTES * FIVE_MINUTES;
            let needed_start = displayed_start - 2_015 * FIVE_MINUTES;
            let fetched_start = price_history_start(end);
            assert!(fetched_start <= needed_start);
            assert_eq!(fetched_start % MINUTE, 0);
            assert_eq!(end - fetched_start, PRICE_HISTORY_MINUTES as u64 * MINUTE);
        }
    }
}
