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

/// Trigger reconciliation of the previous day's historical trades.
pub(super) async fn trigger_previous_day_reconciliation(
    ctx: Arc<MarketContext>,
    trade_pipeline: TradePipeline,
    symbol: &str,
) {
    if is_shutdown(&ctx.shutdown_rx) || !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol) {
        return;
    }

    let today = Utc::now().date_naive();
    let Some(previous_day) = today.pred_opt() else {
        return;
    };

    {
        let marker = ctx.last_daily_backfill.lock().await;
        if marker.as_ref() == Some(&previous_day) {
            return;
        }
    }

    {
        let mut in_progress = ctx.daily_backfill_in_progress.lock().await;
        if *in_progress {
            return;
        }
        *in_progress = true;
    }

    let storage = ctx.storage.clone();
    let fetcher = ctx.spot_fetcher.clone();
    let metrics = ctx.metrics.clone();
    let symbol = symbol.to_string();
    let ctx_handle = ctx.clone();
    let trade_pipeline = trade_pipeline.clone();

    ctx.tasks.clone().spawn("Binance worker", async move {
        if is_shutdown(&ctx_handle.shutdown_rx) {
            let mut in_progress = ctx_handle.daily_backfill_in_progress.lock().await;
            *in_progress = false;
            return;
        }

        let day_str = previous_day.format("%Y-%m-%d").to_string();
        send_system_event(
            &ctx_handle,
            "daily_backfill",
            "starting",
            Some(format!("Reconciling {}", day_str)),
            Some(json!({ "day": day_str })),
        )
        .await;

        let result = reconcile_previous_day(symbol, previous_day, storage, fetcher, metrics).await;
        match result {
            Ok(mut missing_trades) => {
                let added = missing_trades.len();

                if added > 0 {
                    missing_trades.sort_unstable_by_key(|trade| trade.timestamp);

                    let _ = process_historical_trades(
                        &ctx_handle,
                        &trade_pipeline,
                        missing_trades.clone(),
                        TradeIngestPolicy::backfill(),
                    )
                    .await;

                    if let Err(e) = broadcast_historical_snapshot(&ctx_handle).await {
                        error!("Failed to broadcast historical snapshot: {}", e);
                    }

                    send_system_event(
                        &ctx_handle,
                        "daily_backfill",
                        "completed",
                        Some(format!("Inserted {} trades for {}", added, day_str)),
                        Some(json!({ "day": day_str, "inserted": added })),
                    )
                    .await;
                } else {
                    send_system_event(
                        &ctx_handle,
                        "daily_backfill",
                        "completed",
                        Some(format!("No missing trades for {}", day_str)),
                        Some(json!({ "day": day_str, "inserted": 0 })),
                    )
                    .await;
                }

                let mut marker = ctx_handle.last_daily_backfill.lock().await;
                *marker = Some(previous_day);
            }
            Err(TradingError::HistoryNotSelected(_)) => {
                debug!(event = "recovery.paused", symbol = %ctx_handle.binance.symbol, venue = "binance", market = "spot", reason = "chart_not_selected", "daily trade reconciliation paused");
            }
            Err(e) => {
                warn!(event = "recovery.failed", symbol = %ctx_handle.binance.symbol, venue = "binance", market = "spot", day = %previous_day, error = %e, "daily raw-trade reconciliation failed; retry scheduled");
                send_system_event(
                    &ctx_handle,
                    "daily_backfill",
                    "failed",
                    Some(e.to_string()),
                    Some(json!({ "day": day_str })),
                )
                .await;
            }
        }

        let mut in_progress = ctx_handle.daily_backfill_in_progress.lock().await;
        *in_progress = false;
    });
}

pub(super) fn start_daily_reconciliation_task_if_needed(
    ctx: Arc<MarketContext>,
    trade_pipeline: TradePipeline,
) {
    if !ctx.persist_raw_trades || !ctx.daily_reconciliation_settings.enabled {
        return;
    }

    if is_shutdown(&ctx.shutdown_rx) {
        return;
    }

    if ctx
        .daily_reconciliation_task_started
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let ctx_handle = ctx.clone();
        let trade_pipeline = trade_pipeline.clone();
        ctx.tasks
            .clone()
            .service("Binance daily reconciliation", async move {
                run_daily_reconciliation_scheduler(ctx_handle, trade_pipeline).await;
            });
    }
}

pub(super) async fn run_daily_reconciliation_scheduler(
    ctx: Arc<MarketContext>,
    trade_pipeline: TradePipeline,
) {
    let settings = ctx.daily_reconciliation_settings.clone();
    let mut shutdown_rx = ctx.shutdown_rx.clone();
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

        trigger_previous_day_reconciliation(
            ctx.clone(),
            trade_pipeline.clone(),
            &ctx.binance.symbol,
        )
        .await;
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

/// Fetch Binance's published data for the previous day and return missing trades.
pub(super) async fn reconcile_previous_day(
    symbol: String,
    previous_day: NaiveDate,
    storage: Arc<Mutex<DataStorage>>,
    fetcher: Arc<HistoricalDataFetcher>,
    metrics: Arc<MetricsCollector>,
) -> Result<Vec<StoredTrade>> {
    let date_str = previous_day.format("%Y-%m-%d").to_string();
    let existing_trades = {
        let storage_guard = storage.lock().await;
        storage_guard.load_date_data(&date_str)?
    };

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

    let historical_trades = fetcher
        .fetch_historical_trades(&symbol, start_time, end_time)
        .await?;

    if historical_trades.is_empty() {
        return Ok(Vec::new());
    }

    let mut existing_index = HashSet::with_capacity(existing_trades.len().saturating_mul(2).max(1));
    for trade in &existing_trades {
        let _ = existing_index.insert((
            trade.timestamp,
            trade.price,
            trade.quantity,
            trade.is_buyer_maker,
        ));
    }

    let mut missing_trades = Vec::new();
    for trade in historical_trades {
        let key = (
            trade.timestamp,
            trade.price,
            trade.quantity,
            trade.is_buyer_maker,
        );
        if !existing_index.contains(&key) {
            missing_trades.push(trade);
        }
    }

    if missing_trades.is_empty() {
        return Ok(Vec::new());
    }

    metrics.record_trade("previous_day_backfill", missing_trades.len() as f64);
    Ok(missing_trades)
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
        if is_shutdown(&ctx.shutdown_rx) {
            break;
        }

        // Convert from stored integer format to floating point
        let price = trade.price as f64 / ctx.binance.instrument().price_scale();
        let quantity = trade.quantity as f64 / 100000000.0; // 8 decimal places for quantity

        let trade_obj = Trade {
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
        let storage = ctx.storage.lock().await;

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

    if is_shutdown(&ctx.shutdown_rx) || !ctx.spot_fetcher.history_allowed(&ctx.binance.symbol) {
        return;
    }

    // Step 2: Check for gap between stored data and current time
    if last_stored_timestamp > 0 {
        let current_time = current_unix_time();
        let gap_ms = current_time.saturating_sub(last_stored_timestamp);

        if gap_ms > 60000 {
            debug!(event = "recovery.started", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", gap_ms, "stored raw-trade recovery started");

            match detect_and_fill_gap(
                &ctx,
                &spot_trade_pipeline,
                last_stored_timestamp,
                current_time,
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
