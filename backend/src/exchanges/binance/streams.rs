//! Binance streams.
use super::*;
/// Enhanced spot stream with connection management
pub(super) async fn start_enhanced_spot_stream(
    ctx: Arc<MarketContext>,
    connection_manager: Arc<ConnectionManager>,
    trade_pipeline: TradePipeline,
) {
    let trade_pipeline = trade_pipeline.clone();
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut shutdown_rx = ctx.shutdown_rx.clone();

    loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let (ws_stream, reused_stream) = match pending_stream.take() {
            Some(stream) => (stream, true),
            None => match connection_manager.connect().await {
                Ok(stream) => (stream, false),
                Err(e) => {
                    error!("[SPOT] Failed to connect: {}", e);
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                if let Some(last_ts) = process_historical_trades(
                                    &ctx,
                                    &trade_pipeline,
                                    outcome.gap_trades,
                                    TradeIngestPolicy::backfill(),
                                )
                                .await
                                {
                                    connection_manager.update_last_trade(last_ts).await;
                                }
                            }
                            pending_stream = Some(outcome.stream);
                            info!("[SPOT] Reconnection successful");
                            trigger_previous_day_reconciliation(
                                ctx.clone(),
                                trade_pipeline.clone(),
                                &ctx.binance.symbol,
                            )
                            .await;
                        }
                        Err(err) => {
                            error!("[SPOT] Reconnection failed: {}", err);
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        info!("[SPOT] Connected to Binance trade stream");
        ctx.metrics.set_connection_count(1.0);

        if !reused_stream {
            // Check for gap and fill if needed
            let state = connection_manager.get_state().await;
            if state.last_trade_timestamp > 0 {
                let current_time = current_unix_time();
                let gap = current_time.saturating_sub(state.last_trade_timestamp);

                if gap >= 1000 {
                    info!(
                        "[SPOT] Detected gap of {} ms, filling with historical data",
                        gap
                    );
                    match connection_manager
                        .fill_gap(state.last_trade_timestamp, current_time)
                        .await
                    {
                        Ok(trades) => {
                            if let Some(last_ts) = process_historical_trades(
                                &ctx,
                                &trade_pipeline,
                                trades,
                                TradeIngestPolicy::backfill(),
                            )
                            .await
                            {
                                connection_manager.update_last_trade(last_ts).await;
                            }
                        }
                        Err(e) => {
                            error!("[SPOT] Failed to fill gap: {}", e);
                        }
                    }
                }
            }

            trigger_previous_day_reconciliation(
                ctx.clone(),
                trade_pipeline.clone(),
                &ctx.binance.symbol,
            )
            .await;
        }

        // Set up health monitoring
        let ping_interval_secs = connection_manager.ping_interval_secs().max(1);
        let health_check_interval = tokio::time::interval(Duration::from_secs(ping_interval_secs));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                result = shutdown_rx.changed() => {
                    if result.is_err() || is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                // Handle incoming messages
                msg = read.next() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => {
                            // Record WebSocket message metric
                            ctx.metrics.record_ws_message("spot");

                            // Parse the stream message to determine event type
                            if let Ok(stream_msg) = serde_json::from_str::<StreamMessage>(&text) {
                                if stream_msg.stream.contains("@trade") {
                                    match trade_pipeline.try_send_raw(stream_msg.data) {
                                        Ok(()) => {}
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            counter!("ingest_pipeline_drops_total", "stream" => "spot", "stage" => "ingest").increment(1);
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => {
                                            report_pipeline_closed(&ctx, "spot_trade");
                                            break;
                                        }
                                    }
                                }
                            } else {
                                ctx.metrics.record_ws_error("spot", "invalid_stream_format");
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            ctx.metrics.record_ws_message("spot_ping");
                            if let Err(e) = write.send(Message::Pong(payload)).await {
                                error!("Error sending SPOT pong: {}", e);
                                ctx.metrics.record_ws_error("spot", "pong_failed");
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {
                            ctx.metrics.record_ws_message("spot_pong");
                            ctx.last_spot_pong_ts
                                .store(current_unix_time(), Ordering::Relaxed);
                        }
                        Some(Ok(Message::Close(frame))) => {
                            warn!("SPOT stream closed: {:?}", frame);
                            ctx.metrics.record_ws_error("spot", "connection_closed");
                            break;
                        }
                        Some(Err(e)) => {
                            error!("WebSocket error on SPOT stream: {}", e);
                            ctx.metrics.record_ws_error("spot", &e.to_string());
                            break;
                        }
                        None => {
                            warn!("SPOT stream ended");
                            ctx.metrics.record_ws_error("spot", "stream_ended");
                            break;
                        }
                        _ => {}
                    }
                }

                // Periodic health check
                _ = health_check_interval.tick() => {
                    debug!("[SPOT] Performing health check");
                    let now = current_unix_time();
                    let last_ping = ctx.last_spot_ping_ts.load(Ordering::Relaxed);
                    let last_pong = ctx.last_spot_pong_ts.load(Ordering::Relaxed);
                    let pong_timeout_ms = connection_manager
                        .pong_timeout_secs()
                        .saturating_mul(1000);
                    if pong_timeout_ms > 0
                        && last_ping > 0
                        && last_pong < last_ping
                        && now.saturating_sub(last_ping) > pong_timeout_ms
                    {
                        ctx.metrics.record_ws_error("spot", "pong_timeout");
                        break;
                    }
                    if !connection_manager.monitor_health(&mut write).await {
                        ctx.metrics.record_ws_error("spot", "health_ping_failed");
                        break;
                    }
                    ctx.last_spot_ping_ts.store(now, Ordering::Relaxed);
                    // The connection is implicitly healthy if we're still receiving messages
                    let state = connection_manager.get_state().await;
                    debug!("[SPOT] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        ctx.metrics.set_connection_count(0.0);

        if is_shutdown(&shutdown_rx) {
            info!("[SPOT] Stream stopped");
            break;
        }
        warn!("[SPOT] Disconnected from Binance stream");

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    if let Some(last_ts) = process_historical_trades(
                        &ctx,
                        &trade_pipeline,
                        outcome.gap_trades,
                        TradeIngestPolicy::backfill(),
                    )
                    .await
                    {
                        connection_manager.update_last_trade(last_ts).await;
                    }
                }
                pending_stream = Some(outcome.stream);
                info!("[SPOT] Reconnection successful");
                trigger_previous_day_reconciliation(
                    ctx.clone(),
                    trade_pipeline.clone(),
                    &ctx.binance.symbol,
                )
                .await;
            }
            Err(e) => {
                error!("[SPOT] Reconnection failed: {}", e);
                pending_stream = None;
            }
        }
    }
}

/// Enhanced futures stream with connection management
pub(super) async fn start_enhanced_futures_stream(ctx: Arc<MarketContext>) {
    // Subscribe to the Binance perpetual trade stream used for price candles.
    let url = ctx.binance.futures_stream_url();

    // Create custom reconnection config for futures
    let config = reconnection_config(&ctx.binance);

    let futures_fetcher = ctx.futures_fetcher.clone();
    let connection_manager = Arc::new(ConnectionManager::with_config(
        url,
        "FUTURES",
        ctx.binance.symbol.clone(),
        futures_fetcher,
        config,
    ));
    let trade_tx = spawn_futures_trade_pipeline(ctx.clone(), connection_manager.clone());
    let open_interest_tx = spawn_open_interest_pipeline(ctx.clone());
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut shutdown_rx = ctx.shutdown_rx.clone();

    spawn_open_interest_backfill_monitor(ctx.clone(), open_interest_tx.clone());

    // Spawn background task for open interest updates
    {
        let ctx_handle = ctx.clone();
        let mut shutdown_rx = ctx.shutdown_rx.clone();
        let open_interest_tx = open_interest_tx.clone();
        ctx.tasks.clone().service("Binance OI polling", async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut consecutive_failures = 0u32;
            let mut last_success = Instant::now();
            loop {
                tokio::select! {
                    result = shutdown_rx.changed() => {
                        if result.is_err() || is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    _ = interval.tick() => {}
                }

                if is_shutdown(&shutdown_rx) {
                    break;
                }

                match fetch_current_open_interest(&ctx_handle).await {
                    Ok(oi) => {
                        if consecutive_failures > 0 {
                            info!(
                                failed_attempts = consecutive_failures,
                                "open-interest polling recovered"
                            );
                        }
                        consecutive_failures = 0;
                        last_success = Instant::now();
                        let observed_at = current_unix_time();
                        let sample = OpenInterestSample {
                            value: oi,
                            price: None,
                            timestamp_ms: observed_at,
                        };
                        match open_interest_tx.try_send(sample) {
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Full(_)) => {
                                counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "open_interest").increment(1);
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => {
                                report_pipeline_closed(&ctx_handle, "futures_open_interest_poll");
                                break;
                            }
                        }
                        debug!("[OI API] {} BTC", oi);
                    }
                    Err(e) => {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        let stale_for = last_success.elapsed();
                        if stale_for >= Duration::from_millis(OPEN_INTEREST_STALE_MS) {
                            warn!(
                                failed_attempts = consecutive_failures,
                                stale_for_ms = stale_for.as_millis() as u64,
                                error = %e,
                                "open-interest polling remains unavailable; retaining the last valid observation"
                            );
                        } else {
                            debug!(
                                failed_attempts = consecutive_failures,
                                error = %e,
                                "transient open-interest poll failure; the next scheduled poll will retry"
                            );
                        }
                    }
                }
            }
        });
    }

    loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let ws_stream = match pending_stream.take() {
            Some(stream) => stream,
            None => match connection_manager.connect().await {
                Ok(stream) => stream,
                Err(e) => {
                    error!("[FUTURES] Failed to connect: {}", e);
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                debug!(
                                    "[FUTURES] Gap trades ({}) ignored for futures stream",
                                    outcome.gap_trades.len()
                                );
                            }
                            pending_stream = Some(outcome.stream);
                            info!("[FUTURES] Reconnection successful");
                        }
                        Err(err) => {
                            error!("[FUTURES] Reconnection failed: {}", err);
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        info!("[FUTURES] Connected to Binance stream");
        ctx.metrics.set_connection_count(2.0); // Both spot and futures connected
        let ping_interval_secs = connection_manager.ping_interval_secs().max(1);
        let health_check_interval = tokio::time::interval(Duration::from_secs(ping_interval_secs));
        tokio::pin!(health_check_interval);

        let (mut write, mut read) = ws_stream.split();

        loop {
            tokio::select! {
                        result = shutdown_rx.changed() => {
                            if result.is_err() || is_shutdown(&shutdown_rx) {
                                break;
                            }
                        }
                        msg = read.next() => {
                            match msg {
                                Some(Ok(Message::Text(text))) => {
                                    ctx.metrics.record_ws_message("futures");

                                    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                        let stream_type = parsed["stream"].as_str().unwrap_or("");
                                        let data_field = &parsed["data"];

                                        if stream_type.ends_with("@trade") {
                                            if is_non_positive_trade_payload(data_field) {
                                                counter!(
                                                    "market_events_ignored_total",
                                                    "stream" => "futures",
                                                    "reason" => "non_positive_trade"
                                                )
                                                .increment(1);
                                                debug!(
                                                    event_type = data_field["e"].as_str().unwrap_or("unknown"),
                                                    symbol = data_field["s"].as_str().unwrap_or("unknown"),
                                                    "ignored non-positive futures trade event"
                                                );
                                                continue;
                                            }
                                            match trade_tx.try_send(data_field.clone()) {
                                                Ok(()) => {}
                                                Err(mpsc::error::TrySendError::Full(_)) => {
                                                    counter!("ingest_pipeline_drops_total", "stream" => "futures", "stage" => "ingest").increment(1);
                                                }
                                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                                    report_pipeline_closed(&ctx, "futures_trade");
                                                    break;
                                                }
                                            }
                                        }
                                    } else {
                                        ctx.metrics.record_ws_error("futures", "invalid_json");
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    ctx.metrics.record_ws_message("futures_ping");
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        error!("Error sending FUTURES pong: {}", e);
                                        ctx.metrics.record_ws_error("futures", "pong_failed");
                                        break;
                                    }
                                }
                                Some(Ok(Message::Pong(_))) => {
                                    ctx.metrics.record_ws_message("futures_pong");
                                    ctx.last_futures_pong_ts
                                        .store(current_unix_time(), Ordering::Relaxed);
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    warn!("FUTURES stream closed: {:?}", frame);
                                    ctx.metrics.record_ws_error("futures", "connection_closed");
                                    break;
                                }
                                Some(Err(e)) => {
                                    error!("WebSocket error on FUTURES stream: {}", e);
                                    ctx.metrics.record_ws_error("futures", &e.to_string());
                                    break;
                                }
                                None => {
                                    warn!("FUTURES stream ended");
                                    ctx.metrics.record_ws_error("futures", "stream_ended");
                                    break;
                                }
                                _ => {}
                            }
                        }

                _ = health_check_interval.tick() => {
                    debug!("[FUTURES] Performing health check");
                    let now = current_unix_time();
                    let last_ping = ctx.last_futures_ping_ts.load(Ordering::Relaxed);
                    let last_pong = ctx.last_futures_pong_ts.load(Ordering::Relaxed);
                    let pong_timeout_ms = connection_manager
                        .pong_timeout_secs()
                        .saturating_mul(1000);
                    if pong_timeout_ms > 0
                        && last_ping > 0
                        && last_pong < last_ping
                        && now.saturating_sub(last_ping) > pong_timeout_ms
                    {
                        ctx.metrics.record_ws_error("futures", "pong_timeout");
                        break;
                    }
                    if !connection_manager.monitor_health(&mut write).await {
                        ctx.metrics.record_ws_error("futures", "health_ping_failed");
                        break;
                    }
                    ctx.last_futures_ping_ts
                        .store(now, Ordering::Relaxed);
                    let state = connection_manager.get_state().await;
                    debug!("[FUTURES] Connection uptime: {} seconds, trades processed: {}",
                        state.uptime_seconds(), state.trades_processed);
                }
            }
        }

        ctx.metrics.set_connection_count(1.0); // Only spot connected

        if is_shutdown(&shutdown_rx) {
            info!("[FUTURES] Stream stopped");
            break;
        }
        warn!("[FUTURES] Disconnected from Binance stream");

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    debug!(
                        "[FUTURES] Gap trades ({}) ignored for futures stream",
                        outcome.gap_trades.len()
                    );
                }
                pending_stream = Some(outcome.stream);
                info!("[FUTURES] Reconnection successful");
            }
            Err(e) => {
                error!("[FUTURES] Reconnection failed: {}", e);
                pending_stream = None;
                // Continue loop to retry
            }
        }
    }
}
