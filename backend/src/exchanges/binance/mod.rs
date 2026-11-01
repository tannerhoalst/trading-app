//! Binance stream wiring and shared connector helpers.
mod pipeline;
mod reconciliation;
pub(crate) mod rest;
mod streams;
mod types;
use pipeline::*;
use reconciliation::*;
use rest::*;
use streams::*;
use types::*;
pub(crate) mod derivatives;
use crate::api::publish::{
    broadcast_all_updates, broadcast_historical_snapshot, send_system_event,
};
use crate::app::market::{DailyReconciliationSettings, MarketContext};
pub mod connection;
pub mod history;
use chrono::{DateTime, Days, Duration as ChronoDuration, NaiveDate, TimeZone, Utc};
use futures_util::{SinkExt, StreamExt};
use metrics::counter;
use serde::Deserialize;
use std::collections::HashSet;
use std::convert::{TryFrom, TryInto};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch, Mutex};
use tokio_tungstenite::{tungstenite::protocol::Message, MaybeTlsStream, WebSocketStream};
use tracing::{debug, error, info, warn};

// === Connection Management ===
use crate::exchanges::binance::connection::{
    current_unix_time, ConnectionManager, ReconnectionConfig,
};
use crate::ingestion::aggregation::{MarketKind, NormalizedTrade, Venue};

// === MATH MODULES ===
use crate::domain::HistoricalMinute;
use crate::indicators::candles::TradeType;
use crate::storage::{DataStorage, StoredTrade};

// === Professional Features ===
use crate::config::BinanceConfig;
use crate::error::{Result, TradingError};
use crate::exchanges::binance::history::HistoricalDataFetcher;
use crate::metrics::{MetricsCollector, PerfTimer};
use serde_json::{json, Value};

// === Shared State ===
// Rate limiting for broadcasts
const OPEN_INTEREST_BACKFILL_COOLDOWN_MS: u64 = 120_000;
const OPEN_INTEREST_LOOKBACK_MS: u64 = 2 * 60 * 60 * 1000;
const BACKFILL_CHECK_INTERVAL_SECS: u64 = 30;
const OPEN_INTEREST_STALE_MS: u64 = 120_000;
const STORED_TRADE_GAP_THRESHOLD_MS: u64 = 60_000;

fn reconnection_config(config: &BinanceConfig) -> ReconnectionConfig {
    ReconnectionConfig {
        initial_delay_ms: config.reconnect_delay_ms,
        max_delay_ms: config.max_reconnect_delay_ms,
        backoff_factor: config.reconnect_backoff_factor,
        reset_after_seconds: config.reconnect_reset_after_secs,
        connection_timeout_seconds: config.connection_timeout_secs,
        ping_interval_seconds: config.heartbeat_interval_secs,
        pong_timeout_seconds: config.pong_timeout_secs,
        max_backfill_window_ms: config.max_backfill_window_ms,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct StoredTradeGapSummary {
    count: usize,
    largest_gap_ms: u64,
}

fn summarize_stored_trade_gaps(trades: &[StoredTrade]) -> StoredTradeGapSummary {
    trades
        .windows(2)
        .fold(StoredTradeGapSummary::default(), |mut summary, pair| {
            let gap_ms = pair[1].timestamp.saturating_sub(pair[0].timestamp);
            if gap_ms > STORED_TRADE_GAP_THRESHOLD_MS {
                summary.count += 1;
                summary.largest_gap_ms = summary.largest_gap_ms.max(gap_ms);
            }
            summary
        })
}

fn is_shutdown(shutdown_rx: &watch::Receiver<bool>) -> bool {
    *shutdown_rx.borrow()
}

fn report_pipeline_closed(ctx: &MarketContext, pipeline: &str) {
    if !is_shutdown(&ctx.shutdown_rx) {
        error!(pipeline, "market-data pipeline closed unexpectedly");
    }
}

fn pipeline_capacity(ctx: &MarketContext) -> usize {
    ctx.pipeline_buffer_size.max(1)
}

fn should_attempt_backfill(marker: &AtomicU64, now: u64, cooldown_ms: u64) -> bool {
    let last = marker.load(Ordering::Relaxed);
    if now.saturating_sub(last) < cooldown_ms {
        return false;
    }
    marker.store(now, Ordering::Relaxed);
    true
}

fn clamp_backfill_window(last_ts: u64, now: u64, max_lookback_ms: u64) -> (u64, u64) {
    let mut start = if last_ts == 0 {
        now.saturating_sub(max_lookback_ms)
    } else {
        last_ts.saturating_add(1)
    };
    if now.saturating_sub(start) > max_lookback_ms {
        start = now.saturating_sub(max_lookback_ms);
    }
    (start, now)
}

fn parse_value_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_value_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse::<u64>().ok(),
        _ => None,
    }
}

fn is_non_positive_trade_payload(value: &Value) -> bool {
    let price = value.get("p").and_then(parse_value_f64);
    let quantity = value.get("q").and_then(parse_value_f64);
    matches!((price, quantity), (Some(price), Some(quantity)) if price <= 0.0 || quantity <= 0.0)
}

/// Enhanced main entry point with robust reconnection and data continuity
pub async fn start_binance_stream(ctx: Arc<MarketContext>) {
    debug!(symbol = %ctx.binance.symbol, venue = "binance", "starting market-data streams");
    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    // Prepare spot connection manager and pipelines before startup replay/backfill
    let config = reconnection_config(&ctx.binance);

    let spot_fetcher = ctx.spot_fetcher.clone();
    let spot_connection_manager = Arc::new(ConnectionManager::with_config(
        ctx.binance.spot_stream_url(),
        "SPOT",
        ctx.binance.symbol.clone(),
        spot_fetcher,
        config,
    ));
    let spot_trade_pipeline =
        spawn_spot_trade_pipeline(ctx.clone(), spot_connection_manager.clone());
    start_daily_reconciliation_task_if_needed(ctx.clone(), spot_trade_pipeline.clone());

    let recovery_ctx = ctx.clone();
    let recovery_pipeline = spot_trade_pipeline.clone();
    ctx.tasks
        .spawn("Binance stored trade recovery", async move {
            restore_trade_tail(recovery_ctx, recovery_pipeline).await;
        });

    ctx.tasks.service(
        "Binance spot socket",
        start_enhanced_spot_stream(ctx.clone(), spot_connection_manager, spot_trade_pipeline),
    );
    ctx.tasks.service(
        "Binance futures socket",
        start_enhanced_futures_stream(ctx.clone()),
    );
    crate::app::lifecycle::wait_for_shutdown(&mut ctx.shutdown_rx.clone()).await;
}
