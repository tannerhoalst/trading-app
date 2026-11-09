//! Binance reconciliation.
use super::*;
pub(super) async fn detect_and_fill_gap(
    ctx: &MarketContext,
    trade_pipeline: &TradePipeline,
    last_timestamp: u64,
    current_timestamp: u64,
) -> Result<()> {
    if last_timestamp == 0 || !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol) {
        return Ok(()); // No recovery needed or this chart is not selected.
    }

    let gap_ms = current_timestamp.saturating_sub(last_timestamp);

    // A recoverable gap is a normal startup/reconnection condition. Escalate only
    // when the configured historical window cannot recover it.
    if gap_ms > 3_600_000 {
        return Err(TradingError::DataGap(last_timestamp, current_timestamp));
    }
    if gap_ms > 60_000 {
        debug!("Recoverable data gap detected: {} ms", gap_ms);
        counter!("data_gaps_detected_total", "stream" => "spot").increment(1);
    }

    debug!(symbol = %ctx.binance.symbol, gap_ms, "recovering spot trade history");

    // Use historical fetcher to fill the gap
    match ctx
        .spot_fetcher
        .fill_gap(&ctx.binance.symbol, last_timestamp, current_timestamp)
        .await
    {
        Ok(trades) => {
            debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "spot", trades = trades.len(), "raw trades fetched");
            let _ = process_historical_trades(
                ctx,
                trade_pipeline,
                trades,
                TradeIngestPolicy::backfill(),
            )
            .await;
            Ok(())
        }
        Err(e @ TradingError::HistoryNotSelected(_)) => Err(e),
        Err(e) => {
            ctx.metrics.record_ws_error("historical", "gap_fill_failed");
            Err(e)
        }
    }
}

/// Download while selected, then hand the complete batch to a supervised, draining writer job.
pub(super) async fn trigger_previous_day_reconciliation(ctx: Arc<MarketContext>) {
    if !ctx.persist_raw_trades
        || !ctx.daily_reconciliation_settings.enabled
        || is_shutdown(&ctx.session.shutdown_rx)
        || !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol)
    {
        return;
    }
    let Some(previous_day) = Utc::now().date_naive().pred_opt() else {
        return;
    };
    let Some(completion) =
        claim_daily_reconciliation(ctx.state.last_daily_backfill.clone(), previous_day)
    else {
        return;
    };
    ctx.session.tasks.clone().spawn("Binance reconciliation download", async move {
        let day_str = previous_day.format("%Y-%m-%d").to_string();
        send_system_event(&ctx.publisher, "daily_backfill", "starting",
            Some(format!("Reconciling {day_str}")), Some(json!({ "day": day_str }))).await;
        match download_previous_day(&ctx.binance.symbol, previous_day, &ctx.spot_fetcher).await {
            Ok(trades) => {
                // No await between admission and supervision: shutdown either skips this handoff
                // or joins the entire write/acknowledgement phase before changing markets.
                start_reconciliation_write(ctx, previous_day, trades, completion);
            }
            Err(TradingError::HistoryNotSelected(_)) => {
                debug!(event = "recovery.paused", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", reason = "chart_not_selected", "daily trade reconciliation paused");
            }
            Err(error) => report_reconciliation_failure(&ctx, previous_day, &error).await,
        }
    });
}

fn start_reconciliation_write(
    ctx: Arc<MarketContext>,
    day: NaiveDate,
    trades: Vec<StoredTrade>,
    mut completion: tokio::sync::OwnedMutexGuard<Option<NaiveDate>>,
) {
    ctx.session.tasks.clone().spawn_writer("Binance reconciliation write", async move {
        let result = ctx.state.storage.lock().await.reconcile_day(day, trades).await;
        match result {
            Ok(inserted) => {
                // The writer acknowledgement is the only successful completion boundary.
                *completion = Some(day);
                ctx.metrics.record_trade("previous_day_backfill", inserted as f64);
                info!(event = "recovery.persisted", symbol = %ctx.binance.symbol, venue = "binance",
                    market = "spot", %day, inserted, "daily raw-trade reconciliation persisted");
                send_system_event(&ctx.publisher, "daily_backfill", "completed",
                    Some(format!("Persisted {inserted} recovered trades for {day}")),
                    Some(json!({ "day": day.to_string(), "inserted": inserted }))).await;
            }
            Err(error) => report_reconciliation_failure(&ctx, day, &error).await,
        }
    });
}

async fn report_reconciliation_failure(ctx: &MarketContext, day: NaiveDate, error: &TradingError) {
    warn!(event = "recovery.failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", %day, %error,
        "daily raw-trade reconciliation failed; day remains eligible for retry");
    send_system_event(
        &ctx.publisher,
        "daily_backfill",
        "failed",
        Some(error.to_string()),
        Some(json!({ "day": day.to_string() })),
    )
    .await;
}

/// The owned guard is the running state. Cancellation drops it without changing the marker.
/// Check completion under the same lock used to claim the job, avoiding duplicate admission.
fn claim_daily_reconciliation(
    marker: Arc<Mutex<Option<NaiveDate>>>,
    day: NaiveDate,
) -> Option<tokio::sync::OwnedMutexGuard<Option<NaiveDate>>> {
    let completion = marker.try_lock_owned().ok()?;
    if *completion == Some(day) {
        return None;
    }
    Some(completion)
}

pub(super) fn start_daily_reconciliation_task_if_needed(ctx: Arc<MarketContext>) {
    if !ctx.persist_raw_trades || !ctx.daily_reconciliation_settings.enabled {
        return;
    }

    if is_shutdown(&ctx.session.shutdown_rx) {
        return;
    }

    if ctx
        .session
        .daily_reconciliation_task_started
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let ctx_handle = ctx.clone();
        ctx.session
            .tasks
            .clone()
            .service("Binance daily reconciliation", async move {
                run_daily_reconciliation_scheduler(ctx_handle).await;
            });
    }
}

pub(super) async fn run_daily_reconciliation_scheduler(ctx: Arc<MarketContext>) {
    let settings = ctx.daily_reconciliation_settings.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    'scheduler: loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let now = Utc::now();
        let next_run = next_scheduled_run(now, &settings);

        let wait_duration = match next_run.signed_duration_since(now).to_std() {
            Ok(duration) => duration,
            Err(_) => Duration::from_secs(0),
        };

        if wait_duration.as_secs() > 0 {
            let sleep = tokio::time::sleep(wait_duration);
            tokio::pin!(sleep);
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || is_shutdown(&shutdown_rx) {
                        break 'scheduler;
                    }
                }
                _ = &mut sleep => {}
            }
        }

        if is_shutdown(&shutdown_rx) {
            break;
        }

        trigger_previous_day_reconciliation(ctx.clone()).await;
    }
}

pub(super) fn next_scheduled_run(
    now: DateTime<Utc>,
    settings: &DailyReconciliationSettings,
) -> DateTime<Utc> {
    let grace = ChronoDuration::minutes(settings.grace_minutes as i64);
    let today = now.date_naive();

    let publish_naive = today.and_time(settings.publish_time_utc);
    let mut candidate = Utc.from_utc_datetime(&publish_naive) + grace;

    if candidate <= now {
        let next_day = today
            .checked_add_days(Days::new(1))
            .expect("failed to compute next day for schedule");
        let next_naive = next_day.and_time(settings.publish_time_utc);
        candidate = Utc.from_utc_datetime(&next_naive) + grace;
    }

    candidate
}

/// Fetch the requested UTC day; disk comparison happens inside the writer after download.
async fn download_previous_day(
    symbol: &str,
    previous_day: NaiveDate,
    fetcher: &HistoricalDataFetcher,
) -> Result<Vec<StoredTrade>> {
    let Some(start_dt) = previous_day.and_hms_opt(0, 0, 0) else {
        return Ok(Vec::new());
    };
    let start_time = start_dt
        .and_utc()
        .timestamp_millis()
        .try_into()
        .map_err(|_| TradingError::SystemError("Invalid start timestamp".to_string()))?;

    let next_day = previous_day
        .checked_add_days(Days::new(1))
        .ok_or_else(|| TradingError::SystemError("Failed to compute next day".to_string()))?;
    let Some(end_dt) = next_day.and_hms_opt(0, 0, 0) else {
        return Ok(Vec::new());
    };
    let end_time = end_dt
        .and_utc()
        .timestamp_millis()
        .checked_sub(1)
        .ok_or_else(|| TradingError::SystemError("Invalid end timestamp".to_string()))?
        .try_into()
        .map_err(|_| TradingError::SystemError("Invalid end timestamp".to_string()))?;

    fetcher
        .fetch_historical_trades(symbol, start_time, end_time)
        .await
}

/// Process historical trades retrieved from the API and report the last timestamp applied.
pub(super) async fn process_historical_trades(
    ctx: &MarketContext,
    trade_pipeline: &TradePipeline,
    trades: Vec<StoredTrade>,
    policy: TradeIngestPolicy,
) -> Option<u64> {
    if trades.is_empty() {
        debug!(symbol = %ctx.binance.symbol, "no recovered trades to enqueue");
        return None;
    }

    debug!(event = "recovery.enqueue", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", source = "rest", trades = trades.len(), "enqueueing recovered raw trades");

    let mut processed = 0usize;
    let mut skipped = 0usize;
    let mut last_timestamp = None;

    for trade in trades {
        if is_shutdown(&ctx.session.shutdown_rx) {
            break;
        }

        // Convert from stored integer format to floating point
        let price = trade.price as f64 / ctx.binance.instrument().price_scale();
        let quantity = trade.quantity as f64 / 100000000.0; // 8 decimal places for quantity

        let trade_obj = Trade {
            received_at_ms: 0,
            id: None,
            price,
            quantity,
            is_buyer_maker: trade.is_buyer_maker,
            timestamp: trade.timestamp,
        };

        if !trade_obj.is_valid() {
            skipped += 1;
            continue;
        }

        last_timestamp = Some(trade_obj.timestamp);
        if trade_pipeline
            .send_prepared(trade_obj, policy)
            .await
            .is_err()
        {
            report_pipeline_closed(ctx, "historical_trade");
            break;
        }

        processed += 1;
    }

    info!(
        event = "recovery.enqueued", symbol = %ctx.binance.symbol,
        venue = "binance", market = "spot", source = "rest", processed, skipped,
        "raw-trade recovery queued"
    );

    ctx.metrics.record_trade("historical", processed as f64);
    last_timestamp
}

pub(super) async fn restore_trade_tail(
    ctx: Arc<MarketContext>,
    spot_trade_pipeline: TradePipeline,
) {
    if !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol) {
        debug!(event = "recovery.skipped", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", reason = "chart_not_selected", "stored-trade recovery skipped");
        return;
    }
    // Step 1: Check stored data integrity and find gaps
    let mut last_stored_timestamp = 0u64;
    {
        let storage = ctx.state.storage.lock().await;

        // Load recent data to check for gaps
        let trades = storage.load_today_data().unwrap_or_else(|_| Vec::new());

        if !trades.is_empty() {
            // Find the last timestamp
            if let Some(last_trade) = trades.last() {
                last_stored_timestamp = last_trade.timestamp;
                debug!(symbol = %ctx.binance.symbol, last_stored_timestamp, "raw-trade tail loaded");
            }

            let gap_summary = summarize_stored_trade_gaps(&trades);
            if gap_summary.count > 0 {
                debug!(
                    symbol = %ctx.binance.symbol,
                    gap_count = gap_summary.count,
                    largest_gap_ms = gap_summary.largest_gap_ms,
                    "Archived spot-trade continuity audit complete; gaps do not affect the provenance-aware historical indicators"
                );
            }

            debug!(symbol = %ctx.binance.symbol, trades = trades.len(), "stored raw trades loaded for continuity checks");
        } else {
            debug!(symbol = %ctx.binance.symbol, "no stored raw trades");
        }
    }

    if is_shutdown(&ctx.session.shutdown_rx)
        || !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol)
    {
        return;
    }

    // Step 2: Check for gap between stored data and current time
    if last_stored_timestamp > 0 {
        let current_time_ms = current_unix_time();
        let gap_ms = current_time_ms.saturating_sub(last_stored_timestamp);

        if gap_ms > 60000 {
            debug!(event = "recovery.started", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", gap_ms, "stored raw-trade recovery started");

            match detect_and_fill_gap(
                &ctx,
                &spot_trade_pipeline,
                last_stored_timestamp,
                current_time_ms,
            )
            .await
            {
                Ok(()) => {}
                Err(TradingError::HistoryNotSelected(_)) => {
                    debug!(symbol = %ctx.binance.symbol, "stored-trade recovery paused: chart not selected")
                }
                Err(e) => {
                    warn!(event = "recovery.failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", error = %e, "stored-trade recovery failed")
                }
            }
        }
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    fn recovered(day: NaiveDate) -> Vec<StoredTrade> {
        vec![StoredTrade::new(
            100,
            1,
            false,
            day.and_hms_opt(1, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp_millis() as u64,
        )]
    }

    #[tokio::test]
    async fn shutdown_waits_for_reconciliation_and_completion_follows_the_disk_ack() {
        let directory = tempfile::tempdir().unwrap();
        let ctx = crate::app::test_market(directory.path());
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let mut events = ctx.publisher.live_tx.subscribe();
        let held_storage = ctx.state.storage.lock().await;
        let completion =
            claim_daily_reconciliation(ctx.state.last_daily_backfill.clone(), day).unwrap();
        start_reconciliation_write(ctx.clone(), day, recovered(day), completion);
        ctx.session.tasks.trigger();
        let shutdown = ctx.session.tasks.join();
        tokio::pin!(shutdown);
        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut shutdown)
                .await
                .is_err()
        );
        assert!(events.try_recv().is_err());
        assert!(claim_daily_reconciliation(ctx.state.last_daily_backfill.clone(), day).is_none());
        drop(held_storage);
        tokio::time::timeout(Duration::from_secs(5), shutdown)
            .await
            .unwrap()
            .unwrap();
        assert!(!ctx.session.tasks.failed());
        let event: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["status"], "completed");
        assert_eq!(*ctx.state.last_daily_backfill.lock().await, Some(day));
        assert_eq!(
            ctx.state
                .storage
                .lock()
                .await
                .load_date_data("2026-10-30")
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn failed_reconciliation_does_not_complete_the_day_and_retry_can_succeed() {
        let directory = tempfile::tempdir().unwrap();
        let ctx = crate::app::test_market(directory.path());
        let day = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
        let failure_path = directory.path().join("2026-10-30");
        std::fs::write(&failure_path, "injected directory failure").unwrap();
        let mut events = ctx.publisher.live_tx.subscribe();
        let completion =
            claim_daily_reconciliation(ctx.state.last_daily_backfill.clone(), day).unwrap();
        start_reconciliation_write(ctx.clone(), day, recovered(day), completion);
        ctx.session.tasks.join().await.unwrap();
        assert!(!ctx.session.tasks.failed()); // A finite job may report a retriable write error.
        let event: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["status"], "failed");
        assert!(events.try_recv().is_err());
        assert_eq!(*ctx.state.last_daily_backfill.lock().await, None);
        std::fs::remove_file(failure_path).unwrap();
        let completion =
            claim_daily_reconciliation(ctx.state.last_daily_backfill.clone(), day).unwrap();
        start_reconciliation_write(ctx.clone(), day, recovered(day), completion);
        ctx.session.tasks.join().await.unwrap();
        let event: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(event["status"], "completed");
        assert_eq!(*ctx.state.last_daily_backfill.lock().await, Some(day));
    }

    #[tokio::test]
    async fn daily_admission_is_exclusive_and_cancellation_does_not_complete_the_job() {
        let marker = Arc::new(Mutex::new(None));
        let day = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let permit = claim_daily_reconciliation(marker.clone(), day).unwrap();
        assert!(claim_daily_reconciliation(marker.clone(), day).is_none());
        // Model a cancelled download after admission and before the completion marker is set.
        let pending = async move {
            let _permit = permit;
            std::future::pending::<()>().await;
        };
        assert!(tokio::time::timeout(Duration::from_millis(1), pending)
            .await
            .is_err());
        assert_eq!(*marker.lock().await, None);
        let mut retry = claim_daily_reconciliation(marker.clone(), day).unwrap();
        *retry = Some(day);
        drop(retry);
        assert!(claim_daily_reconciliation(marker.clone(), day).is_none());
        assert!(claim_daily_reconciliation(marker, day.succ_opt().unwrap()).is_some());
    }
}
