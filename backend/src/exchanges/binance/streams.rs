//! Binance streams.
use super::heartbeat::Heartbeat;
use super::*;
/// Enhanced spot stream with connection management
pub(super) async fn start_enhanced_spot_stream(
    ctx: Arc<MarketContext>,
    connection_manager: Arc<ConnectionManager>,
    trade_pipeline: TradePipeline,
) {
    let trade_pipeline = trade_pipeline.clone();
    let mut pending_stream: Option<WebSocketStream<MaybeTlsStream<TcpStream>>> = None;
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();

    loop {
        if is_shutdown(&shutdown_rx) {
            break;
        }

        let (ws_stream, reused_stream) = match pending_stream.take() {
            Some(stream) => (stream, true),
            None => match connection_manager.connect().await {
                Ok(stream) => (stream, false),
                Err(e) => {
                    warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", error = %e, "market-data connection failed");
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

                            trigger_previous_day_reconciliation(ctx.clone()).await;
                        }
                        Err(err) => {
                            warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", error = %err, "market-data connection failed");
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        ctx.metrics.set_connection_count(1.0);

        if !reused_stream {
            // Check for gap and fill if needed
            let state = connection_manager.get_state().await;
            if state.last_trade_timestamp > 0 {
                let current_time_ms = current_unix_time();
                let gap = current_time_ms.saturating_sub(state.last_trade_timestamp);

                if gap >= 1000 {
                    // Recovery failures are logged by the connection manager.
                    if let Ok(trades) = connection_manager
                        .fill_gap(state.last_trade_timestamp, current_time_ms)
                        .await
                    {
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
                }
            }

            trigger_previous_day_reconciliation(ctx.clone()).await;
        }

        // Set up health monitoring
        let mut heartbeat = Heartbeat::new(
            connection_manager.ping_interval_secs(),
            connection_manager.pong_timeout_secs(),
        );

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
                            let received_at_ms = current_unix_time();
                            ctx.state.builder.lock().await.feeds.heartbeat(Venue::Binance, MarketKind::Spot, current_unix_time());
                            // Record WebSocket message metric
                            ctx.metrics.record_ws_message("spot");

                            // Parse the stream message to determine event type
                            if let Ok(stream_msg) = serde_json::from_str::<StreamMessage>(&text) {
                                if stream_msg.stream.contains("@trade") {
                                    tokio::select! {
                                        _ = shutdown_rx.changed() => break,
                                        result = trade_pipeline.send_raw(stream_msg.data, received_at_ms) => {
                                            if result.is_err() {
                                                report_pipeline_closed(&ctx, "spot_trade");
                                                break;
                                            }
                                        }
                                    }
                                }
                            } else {
                                ctx.metrics.record_ws_error("spot", "invalid_stream_format");
                                crate::ingestion::live::mark_trade_gap(&ctx, Venue::Binance, MarketKind::Spot).await;
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            ctx.metrics.record_ws_message("spot_ping");
                            if let Err(e) = write.send(Message::Pong(payload)).await {
                                warn!(event = "feed.heartbeat_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", error = %e, "market-data heartbeat failed");
                                ctx.metrics.record_ws_error("spot", "pong_failed");
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(payload))) => {
                            ctx.state.builder.lock().await.feeds.heartbeat(Venue::Binance, MarketKind::Spot, current_unix_time());
                            ctx.metrics.record_ws_message("spot_pong");
                            heartbeat.acknowledge(&payload, tokio::time::Instant::now());
                        }
                        Some(Ok(Message::Close(frame))) => {
                            debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", ?frame, "market-data stream closed by peer");
                            ctx.metrics.record_ws_error("spot", "connection_closed");
                            break;
                        }
                        Some(Err(e)) => {
                            warn!(event = "feed.read_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", error = %e, "market-data read failed");
                            ctx.metrics.record_ws_error("spot", &e.to_string());
                            break;
                        }
                        None => {
                            debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", "market-data stream ended");
                            ctx.metrics.record_ws_error("spot", "stream_ended");
                            break;
                        }
                        _ => {}
                    }
                }

                // Periodic health check
                _ = tokio::time::sleep_until(heartbeat.deadline()) => {
                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "spot", "checking feed health");
                    let payload = match heartbeat.poll(tokio::time::Instant::now()) {
                        Ok(Some(payload)) => payload,
                        Ok(None) => continue,
                        Err(()) => {
                            ctx.metrics.record_ws_error("spot", "pong_timeout");
                            break;
                        }
                    };
                    if !connection_manager.monitor_health(&mut write, payload).await {
                        ctx.metrics.record_ws_error("spot", "health_ping_failed");
                        break;
                    }
                    let state = connection_manager.get_state().await;
                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "spot", uptime_secs = state.uptime_seconds(), trades_processed = state.trades_processed, "feed status");
                }
            }
        }

        if !crate::research::record(
            &ctx,
            crate::storage::journal::Event::Feed {
                venue: Venue::Binance,
                market: MarketKind::Spot,
                status: "disconnected".into(),
            },
            current_unix_time(),
        )
        .await
        {
            break;
        }
        ctx.state.builder.lock().await.feeds.disconnected(
            Venue::Binance,
            MarketKind::Spot,
            current_unix_time(),
        );
        ctx.metrics.set_connection_count(0.0);

        if is_shutdown(&shutdown_rx) {
            debug!(event = "feed.stopped", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", "market-data stream stopped");
            break;
        }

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

                trigger_previous_day_reconciliation(ctx.clone()).await;
            }
            Err(e) => {
                warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "spot", feed = "trades", error = %e, "market-data connection failed");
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
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();

    spawn_open_interest_backfill_monitor(ctx.clone(), open_interest_tx.clone());

    // Spawn background task for open interest updates
    {
        let ctx_handle = ctx.clone();
        let mut shutdown_rx = ctx.session.shutdown_rx.clone();
        let open_interest_tx = open_interest_tx.clone();
        ctx.session.tasks.clone().service("Binance OI polling", async move {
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
                                symbol = %ctx_handle.binance.symbol, venue = "binance", market = "perpetual",
                                failed_attempts = consecutive_failures,
                                "open-interest polling recovered"
                            );
                        }
                        consecutive_failures = 0;
                        last_success = Instant::now();
                        let observed_at = current_unix_time();
                        let sample = OpenInterestSample {
                            received_at_ms: current_unix_time(),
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
                        debug!(symbol = %ctx_handle.binance.symbol, venue = "binance", market = "perpetual", open_interest_base = oi, "open interest received");
                    }
                    Err(e) => {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        let stale_for = last_success.elapsed();
                        if stale_for >= Duration::from_millis(OPEN_INTEREST_STALE_MS) {
                            warn!(
                                symbol = %ctx_handle.binance.symbol, venue = "binance", market = "perpetual",
                                failed_attempts = consecutive_failures,
                                stale_for_ms = stale_for.as_millis() as u64,
                                error = %e,
                                "open-interest polling remains unavailable; retaining the last valid observation"
                            );
                        } else {
                            debug!(
                                symbol = %ctx_handle.binance.symbol, venue = "binance", market = "perpetual",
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
                    warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", error = %e, "market-data connection failed");
                    match connection_manager.handle_reconnection().await {
                        Ok(outcome) => {
                            if !outcome.gap_trades.is_empty() {
                                debug!(
                                    symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", trades = outcome.gap_trades.len(), "raw recovery omitted from live analytics"
                                );
                            }
                            pending_stream = Some(outcome.stream);
                        }
                        Err(err) => {
                            warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", error = %err, "market-data connection failed");
                            pending_stream = None;
                        }
                    }
                    continue;
                }
            },
        };

        ctx.metrics.set_connection_count(2.0); // Both spot and futures connected
        let mut heartbeat = Heartbeat::new(
            connection_manager.ping_interval_secs(),
            connection_manager.pong_timeout_secs(),
        );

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
                            let received_at_ms = current_unix_time();
                            ctx.state.builder.lock().await.feeds.heartbeat(Venue::Binance, MarketKind::Perpetual, current_unix_time());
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
                                            tokio::select! {
                                                _ = shutdown_rx.changed() => break,
                                                result = trade_tx.send((data_field.clone(), received_at_ms)) => {
                                                    if result.is_err() {
                                                        report_pipeline_closed(&ctx, "futures_trade");
                                                        break;
                                                    }
                                                }
                                            }
                                        }
                                    } else {
                                        ctx.metrics.record_ws_error("futures", "invalid_json");
                                        crate::ingestion::live::mark_trade_gap(&ctx, Venue::Binance, MarketKind::Perpetual).await;
                                    }
                                }
                                Some(Ok(Message::Ping(payload))) => {
                                    ctx.metrics.record_ws_message("futures_ping");
                                    if let Err(e) = write.send(Message::Pong(payload)).await {
                                        warn!(event = "feed.heartbeat_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", error = %e, "market-data heartbeat failed");
                                        ctx.metrics.record_ws_error("futures", "pong_failed");
                                        break;
                                    }
                                }
                                Some(Ok(Message::Pong(payload))) => {
                            ctx.state.builder.lock().await.feeds.heartbeat(Venue::Binance, MarketKind::Perpetual, current_unix_time());
                                    ctx.metrics.record_ws_message("futures_pong");
                                    heartbeat.acknowledge(&payload, tokio::time::Instant::now());
                                }
                                Some(Ok(Message::Close(frame))) => {
                                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", ?frame, "market-data stream closed by peer");
                                    ctx.metrics.record_ws_error("futures", "connection_closed");
                                    break;
                                }
                                Some(Err(e)) => {
                                    warn!(event = "feed.read_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", error = %e, "market-data read failed");
                                    ctx.metrics.record_ws_error("futures", &e.to_string());
                                    break;
                                }
                                None => {
                                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", "market-data stream ended");
                                    ctx.metrics.record_ws_error("futures", "stream_ended");
                                    break;
                                }
                                _ => {}
                            }
                        }

                _ = tokio::time::sleep_until(heartbeat.deadline()) => {
                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", "checking feed health");
                    let payload = match heartbeat.poll(tokio::time::Instant::now()) {
                        Ok(Some(payload)) => payload,
                        Ok(None) => continue,
                        Err(()) => {
                            ctx.metrics.record_ws_error("futures", "pong_timeout");
                            break;
                        }
                    };
                    if !connection_manager.monitor_health(&mut write, payload).await {
                        ctx.metrics.record_ws_error("futures", "health_ping_failed");
                        break;
                    }
                    let state = connection_manager.get_state().await;
                    debug!(symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", uptime_secs = state.uptime_seconds(), trades_processed = state.trades_processed, "feed status");
                }
            }
        }

        if !crate::research::record(
            &ctx,
            crate::storage::journal::Event::Feed {
                venue: Venue::Binance,
                market: MarketKind::Perpetual,
                status: "disconnected".into(),
            },
            current_unix_time(),
        )
        .await
        {
            break;
        }
        ctx.state.builder.lock().await.feeds.disconnected(
            Venue::Binance,
            MarketKind::Perpetual,
            current_unix_time(),
        );
        ctx.metrics.set_connection_count(1.0); // Only spot connected

        if is_shutdown(&shutdown_rx) {
            debug!(event = "feed.stopped", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", "market-data stream stopped");
            break;
        }

        // Handle reconnection
        match connection_manager.handle_reconnection().await {
            Ok(outcome) => {
                if !outcome.gap_trades.is_empty() {
                    debug!(
                        symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", trades = outcome.gap_trades.len(), "raw recovery omitted from live analytics"
                    );
                }
                pending_stream = Some(outcome.stream);
            }
            Err(e) => {
                warn!(event = "feed.connection_failed", symbol = %ctx.binance.symbol, venue = "binance", market = "perpetual", feed = "trades", error = %e, "market-data connection failed");
                pending_stream = None;
                // Continue loop to retry
            }
        }
    }
}
