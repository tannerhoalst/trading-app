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
    let research = ctx.state.research.clone();
    let symbol = ctx.binance.symbol.clone();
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
        // Journal revisions are authoritative over the periodically persisted display cache.
        let snapshot = crate::research::as_of_range(
            research.minutes.directory(),
            &symbol,
            u64::MAX,
            research.minutes.committed_sequence(),
            start / 1000,
            now / 1000 + 1,
        )?;
        let mut canonical: std::collections::BTreeMap<_, _> = rows
            .into_iter()
            .map(|r| (r.candle_open_time_secs, r))
            .collect();
        for row in snapshot.rows {
            canonical.insert(row.candle_open_time_secs, row);
        }
        Ok::<_, String>(canonical.into_values().collect::<Vec<_>>())
    })
    .await
    .map_err(|e| crate::error::TradingError::SystemError(e.to_string()))?
    .map_err(crate::error::TradingError::SystemError)?;
    let count = rows.len();
    // Rebuild the bounded active window, including identities, from persisted inputs.
    // Receipt times retain original lateness decisions; a restart always invalidates coverage.
    if ctx.state.research.events.committed_sequence() > 0 {
        let cutoff = now.saturating_sub(300_000) / 60_000 * 60_000;
        let research = ctx.state.research.clone();
        let symbol = ctx.binance.symbol.clone();
        let mut builder = ctx.state.builder.lock().await.replay_builder();
        builder.seed_enriched_history(
            &rows
                .iter()
                .filter(|r| r.candle_open_time_secs * 1000 < cutoff)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let mut builder = tokio::task::spawn_blocking(move || {
            crate::storage::journal::visit_range(
                research.events.directory(),
                &symbol,
                u64::MAX,
                0,
                research.events.committed_sequence(),
                |record| {
                    if let crate::storage::journal::Event::Trade { trade } = record.event {
                        if record.received_at_ms >= cutoff {
                            builder.ingest(&trade, record.received_at_ms);
                        }
                    }
                    Ok(())
                },
            )?;
            Ok::<_, String>(builder)
        })
        .await
        .map_err(|e| crate::error::TradingError::SystemError(e.to_string()))?
        .map_err(crate::error::TradingError::SystemError)?;
        for venue in crate::domain::Venue::ALL {
            for market in [
                crate::domain::MarketKind::Spot,
                crate::domain::MarketKind::Perpetual,
            ] {
                builder.feeds.disconnected(venue, market, now);
            }
        }
        builder.restore_recent_open_interest(&rows);
        *ctx.state.builder.lock().await = builder;
    } else {
        ctx.state.builder.lock().await.seed_enriched_history(&rows);
    }
    // Imported legacy rows become known now, never at their old exchange timestamps.
    if !rows.is_empty() {
        ctx.state
            .research
            .commit(rows.clone(), "startup_baseline")
            .await
            .map_err(crate::error::TradingError::SystemError)?;
    }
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
            let _publication = ctx.state.research.publication.lock().await;
            let mut buffer = ctx.state.buffer.lock().await;
            // Preserve every existing enriched row, including archives and late corrections.
            buffer.merge_prices(remote);
            let snapshot = buffer.get_all_data();
            drop(buffer);
            if crate::research::commit(&ctx, &snapshot, "price_bootstrap")
                .await
                .is_none()
            {
                return;
            }
            if let Err(error) = broadcast_historical_snapshot(&ctx).await {
                tracing::warn!(%error, "could not publish remote price history");
            }
        }
        Err(error) => {
            tracing::warn!(%error, "remote prices unavailable; local history and live collection remain active")
        }
    }
}

/// Reconcile just the five closed price minutes used by the next research decision.
pub(super) async fn verify_recent_prices(
    ctx: Arc<MarketContext>,
    pass: super::scheduler::HistoryPass,
) {
    const BAR: u64 = 5 * MINUTE;
    loop {
        drop(pass.acquire().await);
        let end = current_unix_time().saturating_sub(2_000) / BAR * BAR;
        let complete = match verify_closed_bar(&ctx, &pass, end).await {
            Ok(complete) => complete,
            Err(error) => {
                tracing::warn!(%error, symbol=%ctx.binance.symbol, "closed price verification deferred");
                false
            }
        };
        let remaining = (end + BAR + 2_000).saturating_sub(current_unix_time());
        tokio::time::sleep(std::time::Duration::from_millis(if complete {
            remaining
        } else {
            remaining.min(30_000)
        }))
        .await;
    }
}

pub(crate) async fn verify_closed_bar(
    ctx: &MarketContext,
    pass: &super::scheduler::HistoryPass,
    end: u64,
) -> Result<bool> {
    let start = end - 5 * MINUTE;
    let range = start / 1000..end / 1000;
    let verified = |r: &TotalData| {
        r.provenance.candle == MetricSource::FuturesKline
            && r.candle_checked_at_ms >= r.candle_open_time_secs * 1000 + MINUTE
    };
    let complete = |rows: &[TotalData]| rows.len() == 5 && rows.iter().all(verified);
    if complete(&ctx.state.buffer.lock().await.range(range.clone())) {
        return Ok(true);
    }
    let candles =
        crate::exchanges::binance::rest::fetch_futures_price_klines(ctx, start, end - 1, pass)
            .await?;
    if candles.is_empty() {
        return Ok(false);
    }
    let _publication = ctx.state.research.publication.lock().await;
    let (updates, ready) = {
        let mut buffer = ctx.state.buffer.lock().await;
        let current = buffer.range(range.clone());
        let mut prices = price_rows(&candles, start);
        prices.retain(|p| {
            !current.iter().any(|r| {
                r.candle_open_time_secs == p.candle_open_time_secs
                    && verified(r)
                    && r.candle == p.candle
            })
        });
        let times: std::collections::BTreeSet<_> =
            prices.iter().map(|p| p.candle_open_time_secs).collect();
        buffer.merge_prices(prices);
        let current = buffer.range(range);
        let ready = complete(&current);
        (
            current
                .into_iter()
                .filter(|r| times.contains(&r.candle_open_time_secs))
                .collect::<Vec<_>>(),
            ready,
        )
    };
    if crate::research::commit(ctx, &updates, "closed_price_verification")
        .await
        .is_none()
    {
        return Err(crate::error::TradingError::SystemError(
            "closed price journal commit failed".into(),
        ));
    }
    for row in updates {
        crate::api::publish::broadcast_all_updates(&ctx.publisher, &row).await;
    }
    Ok(ready)
}

fn price_history_start(now: u64) -> u64 {
    (now / MINUTE * MINUTE).saturating_sub(PRICE_HISTORY_MINUTES as u64 * MINUTE)
}

pub(super) fn price_rows(futures: &[HistoricalMinute], output_start_ms: u64) -> Vec<TotalData> {
    futures
        .iter()
        .filter(|minute| minute.open_time_ms >= output_start_ms)
        .map(|minute| TotalData {
            oi_five_minute: None,
            perp_bands: None,
            candle_checked_at_ms: current_unix_time(),
            revisions: Default::default(),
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
                funding: MetricSource::Unavailable,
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
            let needed_start = displayed_start - 1_439 * FIVE_MINUTES;
            let fetched_start = price_history_start(end);
            assert!(fetched_start <= needed_start);
            assert_eq!(fetched_start % MINUTE, 0);
            assert_eq!(end - fetched_start, PRICE_HISTORY_MINUTES as u64 * MINUTE);
        }
    }
}
