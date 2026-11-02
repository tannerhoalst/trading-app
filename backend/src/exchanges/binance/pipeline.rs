//! Binance pipeline.
use super::*;
pub(super) fn spawn_spot_trade_pipeline(
    ctx: Arc<MarketContext>,
    connection_manager: Arc<ConnectionManager>,
) -> TradePipeline {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<TradeInput>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let (persisted_tx, mut persisted_rx) = mpsc::channel::<TradeEnvelope>(capacity);
    let pipeline = TradePipeline { tx: raw_tx.clone() };

    let ctx_decode = ctx.clone();
    let pipeline_handle = pipeline.clone();
    let ctx_persist = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks.clone().graceful_service("Binance spot decode", async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(input) = msg else { break; };
                    let (trade, policy, trade_id) = match input {
                        TradeInput::Raw(value) => {
                            let raw_trade = match serde_json::from_value::<SpotTrade>(value) {
                                Ok(raw_trade) => raw_trade,
                                Err(err) => {
                                    warn!(event = "feed.invalid_data", symbol = %ctx_decode.binance.symbol, venue = "binance", market = "spot", error = %err, "invalid trade payload");
                                    ctx_decode.metrics.record_ws_error("spot", "invalid_trade_parse");
                                    continue;
                                }
                            };
                            let trade_id = raw_trade.trade_id;
                            let trade = match Trade::try_from(raw_trade) {
                                Ok(trade) => trade,
                                Err(err) => {
                                    warn!(event = "feed.invalid_data", symbol = %ctx_decode.binance.symbol, venue = "binance", market = "spot", error = %err, "invalid trade payload");
                                    ctx_decode.metrics.record_ws_error("spot", "invalid_trade_parse");
                                    continue;
                                }
                            };
                            (trade, TradeIngestPolicy::live(), Some(trade_id))
                        }
                        TradeInput::Prepared(trade, policy) => (trade, policy, None),
                    };

                    let envelope = TradeEnvelope { trade, policy, trade_id };
                    if decoded_tx.send(envelope).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut sequence = SpotTradeSequence::default();
    let ctx_validate = ctx.clone();
    let pipeline_handle = pipeline_handle.clone();
    let connection_manager = connection_manager.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks.clone().graceful_service("Binance spot validate", async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = decoded_rx.recv() => {
                    let Some(envelope) = msg else { break; };
                    if !envelope.trade.is_valid() {
                        warn!(event = "feed.invalid_data", symbol = %ctx_validate.binance.symbol, venue = "binance", market = "spot", "invalid trade data");
                        ctx_validate.metrics.record_ws_error("spot", "invalid_trade_data");
                        continue;
                    }

                    if envelope.policy.update_connection {
                        envelope.trade.log_details("SPOT");
                    }

                    if envelope.policy.update_connection {
                        if let Some((last_ts, current_ts)) = envelope.trade_id.and_then(|id| {
                            sequence.observe(id, envelope.trade.timestamp)
                        }) {
                            warn!(event = "feed.gap", symbol = %ctx_validate.binance.symbol, venue = "binance", market = "spot", last_ts, current_ts,
                                recovery_enabled = ctx_validate.spot_fetcher.history_allowed(&ctx_validate.binance.symbol), "missing trade IDs detected");
                            let ctx_handle = ctx_validate.clone();
                            let pipeline_handle = pipeline_handle.clone();
                            ctx_handle.session.tasks.clone().spawn("Binance worker", async move {
                                if let Err(error) =
                                    detect_and_fill_gap(&ctx_handle, &pipeline_handle, last_ts, current_ts)
                                        .await
                                {
                                    if !matches!(error, TradingError::HistoryNotSelected(_)) {
                                        warn!(event = "recovery.failed", symbol = %ctx_handle.binance.symbol, venue = "binance", market = "spot", %error, "raw-trade recovery failed");
                                    }
                                }
                            });
                        }

                        connection_manager
                            .update_last_trade(envelope.trade.timestamp)
                            .await;
                    }

                    if validated_tx.send(envelope).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks
        .clone()
        .graceful_service("Binance spot persist", async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    msg = validated_rx.recv() => {
                        let Some(envelope) = msg else { break; };
                        if ctx_persist.persist_raw_trades && envelope.policy.persist {
                            let stored_trade = StoredTrade::new(
                                (envelope.trade.price * ctx_persist.binance.instrument().price_scale()).round() as u64,
                                (envelope.trade.quantity * 100000000.0) as u64,
                                envelope.trade.is_buyer_maker,
                                envelope.trade.timestamp,
                            );
                            {
                                let storage = ctx_persist.state.storage.lock().await;
                                if let Err(e) = storage.add_trade_async(stored_trade).await {
                                    error!(symbol = %ctx_persist.binance.symbol, error = %e, "failed to persist spot trade");
                                }
                            }
                        }

                        if persisted_tx.send(envelope).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

    let ctx_aggregate = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks
        .clone()
        .graceful_service("Binance spot aggregate", async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    msg = persisted_rx.recv() => {
                        let Some(envelope) = msg else { break; };
                        let trade = envelope.trade;
                        let timer = PerfTimer::new("spot_trade_processing");

                        // Historical trades have already passed through persistence. They must not
                        // mutate live cumulative analytics, which would count those trades again.
                        if !envelope.policy.aggregate_trade_metrics {
                            ctx_aggregate.metrics.record_trade(
                                "spot_backfill",
                                timer.elapsed_micros() as f64,
                            );
                            continue;
                        }

                        {
                            let mut aggregate = ctx_aggregate.session.market_aggregator.lock().await;
                            let _ = aggregate.record_trade(NormalizedTrade {
                                venue: Venue::Binance,
                                market: MarketKind::Spot,
                                price: trade.price,
                                quantity_base: trade.quantity,
                                is_buy: !trade.is_buyer_maker,
                                timestamp_ms: trade.timestamp,
                            });
                        }

                        let mut builder = ctx_aggregate.state.builder.lock().await;
                        let mut buffer = ctx_aggregate.state.buffer.lock().await;

                        if let Some(total_data) = builder.process_trade(
                            trade.price,
                            trade.quantity,
                            !trade.is_buyer_maker,
                            trade.timestamp,
                            TradeType::Spot,
                        ) {
                            buffer.push(total_data);
                        }

                        ctx_aggregate.metrics.record_trade("spot", timer.elapsed_micros() as f64);
                    }
                }
            }
        });

    pipeline
}

pub(super) fn spawn_open_interest_pipeline(
    ctx: Arc<MarketContext>,
) -> mpsc::Sender<OpenInterestSample> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<OpenInterestSample>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<OpenInterestSample>(capacity);

    let ctx_validate = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks.clone().graceful_service("Binance OI validate", async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(sample) = msg else { break; };
                    if sample.value <= 0.0 || sample.timestamp_ms == 0 {
                        ctx_validate.metrics.record_ws_error("futures", "invalid_open_interest");
                        continue;
                    }
                    if validated_tx.send(sample).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_apply = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session
        .tasks
        .clone()
        .graceful_service("Binance OI aggregate", async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    msg = validated_rx.recv() => {
                        let Some(sample) = msg else { break; };
                        let mut aggregate = ctx_apply.session.market_aggregator.lock().await;
                        let accepted = aggregate.update_open_interest(
                            Venue::Binance,
                            sample.value,
                            sample.timestamp_ms,
                        );
                        metrics::counter!(
                            "aggregate_open_interest_updates_total",
                            "venue" => Venue::Binance.as_str(),
                            "status" => if accepted { "accepted" } else { "rejected" }
                        )
                        .increment(1);
                        if !accepted {
                            continue;
                        }
                        ctx_apply.session.last_open_interest_ts
                            .fetch_max(sample.timestamp_ms, Ordering::Relaxed);
                        if let Some(price) = sample.price {
                            let _ = aggregate.update_perpetual_price(
                                Venue::Binance,
                                price,
                                sample.timestamp_ms,
                            );
                        }
                    }
                }
            }
        });

    raw_tx
}

pub(super) fn spawn_futures_trade_pipeline(
    ctx: Arc<MarketContext>,
    connection_manager: Arc<ConnectionManager>,
) -> mpsc::Sender<Value> {
    let capacity = pipeline_capacity(&ctx);
    let (raw_tx, mut raw_rx) = mpsc::channel::<Value>(capacity);
    let (decoded_tx, mut decoded_rx) = mpsc::channel::<Trade>(capacity);
    let (validated_tx, mut validated_rx) = mpsc::channel::<Trade>(capacity);
    let (persisted_tx, mut persisted_rx) = mpsc::channel::<Trade>(capacity);

    let ctx_decode = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks.clone().graceful_service("Binance futures decode", async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = raw_rx.recv() => {
                    let Some(value) = msg else { break; };
                    let raw_trade = match serde_json::from_value::<PerpTrade>(value) {
                        Ok(raw_trade) => raw_trade,
                        Err(err) => {
                            warn!(event = "feed.invalid_data", symbol = %ctx_decode.binance.symbol, venue = "binance", market = "perpetual", error = %err, "invalid trade payload");
                            ctx_decode.metrics.record_ws_error("futures", "invalid_trade_parse");
                            continue;
                        }
                    };
                    let trade = match Trade::try_from(raw_trade) {
                        Ok(trade) => trade,
                        Err(err) => {
                            warn!(event = "feed.invalid_data", symbol = %ctx_decode.binance.symbol, venue = "binance", market = "perpetual", error = %err, "invalid trade payload");
                            ctx_decode.metrics.record_ws_error("futures", "invalid_trade_parse");
                            continue;
                        }
                    };
                    if decoded_tx.send(trade).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let ctx_validate = ctx.clone();
    let connection_manager = connection_manager.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session
        .tasks
        .clone()
        .graceful_service("Binance futures validate", async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    msg = decoded_rx.recv() => {
                        let Some(trade) = msg else { break; };
                        if !trade.is_valid() {
                            ctx_validate.metrics.record_ws_error("futures", "invalid_trade_data");
                            continue;
                        }
                        connection_manager.update_last_trade(trade.timestamp).await;
                        if validated_tx.send(trade).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

    let ctx_persist = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks
        .clone()
        .graceful_service("Binance futures persist", async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if is_shutdown(&shutdown_rx) {
                            break;
                        }
                    }
                    msg = validated_rx.recv() => {
                        let Some(trade) = msg else { break; };
                        if ctx_persist.persist_raw_trades {
                            let stored_trade = StoredTrade::new(
                                (trade.price * ctx_persist.binance.instrument().price_scale()).round() as u64,
                                (trade.quantity * 100_000_000.0) as u64,
                                trade.is_buyer_maker,
                                trade.timestamp,
                            );
                            {
                                let storage = ctx_persist.state.futures_storage.lock().await;
                                if let Err(error) = storage.add_trade_async(stored_trade).await {
                                    warn!(symbol = %ctx_persist.binance.symbol, %error, "failed to persist futures trade");
                                }
                            }
                        }

                        if persisted_tx.send(trade).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

    let ctx_aggregate = ctx.clone();
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    ctx.session.tasks.clone().graceful_service("Binance futures aggregate", async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if is_shutdown(&shutdown_rx) {
                        break;
                    }
                }
                msg = persisted_rx.recv() => {
                    let Some(trade) = msg else { break; };
                    let timer = PerfTimer::new("futures_trade_processing");
                    {
                        let mut aggregate = ctx_aggregate.session.market_aggregator.lock().await;
                        let _ = aggregate.record_trade(NormalizedTrade {
                            venue: Venue::Binance,
                            market: MarketKind::Perpetual,
                            price: trade.price,
                            quantity_base: trade.quantity,
                            is_buy: !trade.is_buyer_maker,
                            timestamp_ms: trade.timestamp,
                        });
                    }
                    let mut builder = ctx_aggregate.state.builder.lock().await;
                    let mut buffer = ctx_aggregate.state.buffer.lock().await;

                    if let Some(total_data) = builder.process_trade(
                        trade.price,
                        trade.quantity,
                        !trade.is_buyer_maker,
                        trade.timestamp,
                        TradeType::Perp,
                    ) {
                        buffer.push(total_data.clone());

                        broadcast_all_updates(&ctx_aggregate.publisher, &total_data).await;
                    } else {
                        if let Some(current_data) = builder.get_current_candle_data() {
                            broadcast_all_updates(&ctx_aggregate.publisher, &current_data).await;
                        }
                    }

                    ctx_aggregate.metrics.record_trade("futures", timer.elapsed_micros() as f64);
                }
            }
        }
    });

    raw_tx
}
