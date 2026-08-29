use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use tracing::{debug, info, warn};

use super::binance::BinanceContext;
use super::connection_manager::current_unix_time;
use super::market_aggregate::{MarketKind, NormalizedTrade, Venue};
use super::outbound::WebSocketMessage;
use crate::math::trades::TradeType;

const OKX_BTC_USDT_SWAP_CONTRACT_BTC: f64 = 0.01;
const MEXC_BTC_USDT_CONTRACT_BTC: f64 = 0.0001;

#[derive(Debug, Clone, Copy)]
enum Adapter {
    BybitSpot,
    BybitPerpetual,
    Okx,
    Bitget,
    MexcSpot,
    MexcPerpetual,
    Hyperliquid,
}

#[derive(Debug, Clone, Copy)]
struct AdapterRatePolicy {
    /// Venue-specific floor for connection attempts. The shared exponential backoff can be slower.
    min_reconnect_delay_ms: u64,
    heartbeat_secs: u64,
    silence_timeout_secs: u64,
}

impl Adapter {
    const ALL: [Self; 7] = [
        Self::BybitSpot,
        Self::BybitPerpetual,
        Self::Okx,
        Self::Bitget,
        Self::MexcSpot,
        Self::MexcPerpetual,
        Self::Hyperliquid,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::BybitSpot => "bybit_spot",
            Self::BybitPerpetual => "bybit_perpetual",
            Self::Okx => "okx",
            Self::Bitget => "bitget",
            Self::MexcSpot => "mexc_spot",
            Self::MexcPerpetual => "mexc_perpetual",
            Self::Hyperliquid => "hyperliquid",
        }
    }

    fn url(self, ctx: &BinanceContext) -> &str {
        match self {
            Self::BybitSpot => &ctx.aggregation.bybit_spot_ws_url,
            Self::BybitPerpetual => &ctx.aggregation.bybit_perp_ws_url,
            Self::Okx => &ctx.aggregation.okx_ws_url,
            Self::Bitget => &ctx.aggregation.bitget_ws_url,
            Self::MexcSpot => &ctx.aggregation.mexc_spot_ws_url,
            Self::MexcPerpetual => &ctx.aggregation.mexc_perp_ws_url,
            Self::Hyperliquid => &ctx.aggregation.hyperliquid_ws_url,
        }
    }

    const fn rate_policy(self) -> AdapterRatePolicy {
        match self {
            // Bybit permits 500 connection attempts per five minutes per domain.
            Self::BybitSpot | Self::BybitPerpetual => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 20,
                silence_timeout_secs: 60,
            },
            // OKX permits three connection requests per second per IP and wants ping before 30s.
            Self::Okx => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 20,
                silence_timeout_secs: 60,
            },
            // Bitget permits ten client messages/s and recommends a ping every 30 seconds.
            Self::Bitget => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 25,
                silence_timeout_secs: 50,
            },
            // MEXC's published stream limits are well above these one-shot subscriptions.
            Self::MexcSpot => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 20,
                silence_timeout_secs: 60,
            },
            Self::MexcPerpetual => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 15,
                silence_timeout_secs: 45,
            },
            // Hyperliquid permits at most 30 new connections/minute/IP. 2.5s leaves headroom.
            Self::Hyperliquid => AdapterRatePolicy {
                min_reconnect_delay_ms: 2_500,
                heartbeat_secs: 30,
                silence_timeout_secs: 60,
            },
        }
    }
}

#[derive(Default)]
struct ParsedUpdates {
    trades: Vec<NormalizedTrade>,
    open_interest: Vec<(Venue, f64, u64)>,
    perpetual_prices: Vec<(Venue, f64, u64)>,
}

/// Run all non-Binance public feeds and publish the normalized aggregate once per configured tick.
pub async fn start_aggregate_streams(ctx: Arc<BinanceContext>) {
    info!(
        venues = "binance,bybit,okx,bitget,mexc,hyperliquid",
        spot_vwap_window_secs = ctx.aggregation.spot_vwap_window_secs,
        "Starting aggregate BTC market-data streams"
    );

    let mut tasks = Vec::with_capacity(Adapter::ALL.len() + 1);
    for adapter in Adapter::ALL {
        let adapter_ctx = ctx.clone();
        tasks.push(tokio::spawn(async move {
            run_adapter_forever(adapter_ctx, adapter).await;
        }));
    }
    let publisher_ctx = ctx.clone();
    tasks.push(tokio::spawn(async move {
        run_aggregate_publisher(publisher_ctx).await;
    }));
    for task in tasks {
        let _ = task.await;
    }
}

async fn run_adapter_forever(ctx: Arc<BinanceContext>, adapter: Adapter) {
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    // Hyperliquid spot metadata has REST weight 20. Resolve once per process, not per reconnect.
    let hyperliquid_spot = if matches!(adapter, Adapter::Hyperliquid) {
        resolve_hyperliquid_btc_spot(&ctx).await
    } else {
        String::new()
    };
    let policy = adapter.rate_policy();
    let base_delay_ms = ctx
        .aggregation
        .reconnect_delay_ms
        .max(policy.min_reconnect_delay_ms);
    let max_delay_ms = ctx.aggregation.max_reconnect_delay_ms.max(base_delay_ms);
    let mut reconnect_delay_ms = base_delay_ms;
    loop {
        if shutdown_requested(&shutdown_rx) {
            break;
        }
        let connected_at = Instant::now();
        if let Err(error) =
            run_adapter_connection(&ctx, adapter, &hyperliquid_spot, &mut shutdown_rx).await
        {
            warn!(venue = adapter.name(), %error, "aggregate market-data stream disconnected");
        }
        if shutdown_requested(&shutdown_rx) {
            break;
        }
        let stable = connected_at.elapsed()
            >= Duration::from_secs(ctx.aggregation.reconnect_reset_after_secs);
        if stable {
            reconnect_delay_ms = base_delay_ms;
        }
        let delay = tokio::time::sleep(Duration::from_millis(reconnect_delay_ms));
        tokio::pin!(delay);
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || shutdown_requested(&shutdown_rx) {
                    break;
                }
            }
            () = &mut delay => {}
        }
        if !stable {
            reconnect_delay_ms = ((reconnect_delay_ms as f64)
                * ctx.aggregation.reconnect_backoff_factor)
                .ceil()
                .min(max_delay_ms as f64) as u64;
        }
    }
}

async fn run_adapter_connection(
    ctx: &Arc<BinanceContext>,
    adapter: Adapter,
    hyperliquid_spot: &str,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let connected = tokio::time::timeout(Duration::from_secs(15), connect_async(adapter.url(ctx)))
        .await
        .map_err(|_| "connection timed out".to_string())?
        .map_err(|error| error.to_string())?;
    let (mut socket, _) = connected;
    for subscription in subscriptions(adapter, hyperliquid_spot) {
        socket
            .send(Message::Text(subscription.to_string().into()))
            .await
            .map_err(|error| error.to_string())?;
    }
    info!(
        venue = adapter.name(),
        "aggregate market-data stream connected"
    );

    let mut heartbeat =
        tokio::time::interval(Duration::from_secs(adapter.rate_policy().heartbeat_secs));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut last_received = Instant::now();
    loop {
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || shutdown_requested(shutdown_rx) {
                    let _ = socket.close(None).await;
                    return Ok(());
                }
            }
            _ = heartbeat.tick() => {
                if last_received.elapsed()
                    >= Duration::from_secs(adapter.rate_policy().silence_timeout_secs)
                {
                    return Err(format!(
                        "no frames received for {} seconds",
                        adapter.rate_policy().silence_timeout_secs
                    ));
                }
                let message = heartbeat_message(adapter);
                socket.send(message).await.map_err(|error| error.to_string())?;
            }
            message = socket.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        last_received = Instant::now();
                        ctx.metrics.record_ws_message(adapter.name());
                        if text.as_str() == "pong" {
                            continue;
                        }
                        match serde_json::from_str::<Value>(&text) {
                            Ok(value) => {
                                if let Some(error) = exchange_control_error(&value) {
                                    return Err(error);
                                }
                                apply_updates(ctx, parse_text(adapter, &value, hyperliquid_spot)).await;
                            }
                            Err(error) => {
                                ctx.metrics.record_ws_error(adapter.name(), "invalid_json");
                                debug!(venue = adapter.name(), %error, "ignored invalid aggregate JSON frame");
                            }
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) if matches!(adapter, Adapter::MexcSpot) => {
                        last_received = Instant::now();
                        ctx.metrics.record_ws_message(adapter.name());
                        match decode_mexc_spot(&bytes) {
                            Ok(updates) => apply_updates(ctx, updates).await,
                            Err(error) => debug!(venue = adapter.name(), %error, "ignored invalid MEXC protobuf frame"),
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_received = Instant::now();
                        socket.send(Message::Pong(payload)).await.map_err(|error| error.to_string())?;
                    }
                    Some(Ok(Message::Pong(_))) => last_received = Instant::now(),
                    Some(Ok(Message::Close(frame))) => return Err(format!("closed: {frame:?}")),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error.to_string()),
                    None => return Err("stream ended".to_string()),
                }
            }
        }
    }
}

fn subscriptions(adapter: Adapter, hyperliquid_spot: &str) -> Vec<Value> {
    match adapter {
        Adapter::BybitSpot => vec![json!({"op":"subscribe","args":["publicTrade.BTCUSDT"]})],
        Adapter::BybitPerpetual => vec![json!({
            "op":"subscribe",
            "args":["publicTrade.BTCUSDT","tickers.BTCUSDT"]
        })],
        Adapter::Okx => vec![json!({
            "op":"subscribe",
            "args":[
                {"channel":"trades","instId":"BTC-USDT"},
                {"channel":"trades","instId":"BTC-USDT-SWAP"},
                {"channel":"open-interest","instId":"BTC-USDT-SWAP"}
            ]
        })],
        Adapter::Bitget => vec![json!({
            "op":"subscribe",
            "args":[
                {"instType":"SPOT","channel":"trade","instId":"BTCUSDT"},
                {"instType":"USDT-FUTURES","channel":"trade","instId":"BTCUSDT"},
                {"instType":"USDT-FUTURES","channel":"ticker","instId":"BTCUSDT"}
            ]
        })],
        Adapter::MexcSpot => vec![json!({
            "method":"SUBSCRIPTION",
            "params":["spot@public.aggre.deals.v3.api.pb@100ms@BTCUSDT"]
        })],
        Adapter::MexcPerpetual => vec![
            json!({"method":"sub.deal","param":{"symbol":"BTC_USDT"}}),
            json!({"method":"sub.ticker","param":{"symbol":"BTC_USDT"}}),
        ],
        Adapter::Hyperliquid => vec![
            json!({"method":"subscribe","subscription":{"type":"trades","coin":"BTC"}}),
            json!({"method":"subscribe","subscription":{"type":"activeAssetCtx","coin":"BTC"}}),
            json!({"method":"subscribe","subscription":{"type":"trades","coin":hyperliquid_spot}}),
        ],
    }
}

fn heartbeat_message(adapter: Adapter) -> Message {
    let value = match adapter {
        Adapter::BybitSpot | Adapter::BybitPerpetual => json!({"op":"ping"}).to_string(),
        Adapter::Okx | Adapter::Bitget => "ping".to_string(),
        Adapter::MexcSpot => json!({"method":"PING"}).to_string(),
        Adapter::MexcPerpetual => json!({"method":"ping"}).to_string(),
        Adapter::Hyperliquid => json!({"method":"ping"}).to_string(),
    };
    Message::Text(value.into())
}

fn exchange_control_error(value: &Value) -> Option<String> {
    let event = value.get("event").and_then(Value::as_str);
    let channel = value.get("channel").and_then(Value::as_str);
    let failed = value.get("success").and_then(Value::as_bool) == Some(false)
        || event == Some("error")
        || matches!(channel, Some("error" | "rs.error"));
    if !failed {
        return None;
    }
    let code = value
        .get("code")
        .map(Value::to_string)
        .unwrap_or_else(|| "unknown".to_string());
    let message = value
        .get("msg")
        .or_else(|| value.get("ret_msg"))
        .or_else(|| value.get("data"))
        .map(Value::to_string)
        .unwrap_or_else(|| value.to_string());
    Some(format!("exchange control error {code}: {message}"))
}

async fn apply_updates(ctx: &BinanceContext, updates: ParsedUpdates) {
    for trade in updates.trades {
        {
            let mut aggregate = ctx.market_aggregator.lock().await;
            if !aggregate.record_trade(trade) {
                continue;
            }
        }
        let trade_type = match trade.market {
            MarketKind::Spot => TradeType::Spot,
            MarketKind::Perpetual => TradeType::Perp,
        };
        let mut builder = ctx.builder.lock().await;
        if matches!(trade.market, MarketKind::Perpetual) {
            let _ = builder.process_aggregate_deviation_trade(
                trade.price,
                trade.quantity_btc,
                trade.timestamp_ms,
            );
        }
        let _ = builder.process_supplemental_trade(
            trade.price,
            trade.quantity_btc,
            trade.is_buy,
            trade.timestamp_ms,
            trade_type,
        );
    }
    if !updates.open_interest.is_empty() || !updates.perpetual_prices.is_empty() {
        let mut aggregate = ctx.market_aggregator.lock().await;
        for (venue, value, timestamp_ms) in updates.open_interest {
            let accepted = aggregate.update_open_interest(venue, value, timestamp_ms);
            metrics::counter!(
                "aggregate_open_interest_updates_total",
                "venue" => venue.as_str(),
                "status" => if accepted { "accepted" } else { "rejected" }
            )
            .increment(1);
        }
        for (venue, price, timestamp_ms) in updates.perpetual_prices {
            let _ = aggregate.update_perpetual_price(venue, price, timestamp_ms);
        }
    }
}

async fn run_aggregate_publisher(ctx: Arc<BinanceContext>) {
    let mut shutdown_rx = ctx.shutdown_rx.clone();
    let mut interval =
        tokio::time::interval(Duration::from_millis(ctx.aggregation.publish_interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_open_interest = None::<f64>;
    let mut last_profile_venue_mask = None::<u8>;
    let mut announced = false;
    loop {
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || shutdown_requested(&shutdown_rx) {
                    break;
                }
            }
            _ = interval.tick() => {}
        }
        let now = current_unix_time();
        let snapshot = {
            let mut aggregate = ctx.market_aggregator.lock().await;
            aggregate.snapshot(now)
        };
        let Some(snapshot) = snapshot else {
            continue;
        };
        metrics::gauge!("aggregate_venue_coverage", "leg" => "spot")
            .set(snapshot.spot_venue_count as f64);
        metrics::gauge!("aggregate_venue_coverage", "leg" => "perpetual")
            .set(snapshot.perp_venue_count as f64);
        metrics::gauge!("aggregate_venue_coverage", "leg" => "open_interest")
            .set(snapshot.open_interest_venue_count as f64);
        metrics::gauge!("aggregate_open_interest_btc", "venue" => "all")
            .set(snapshot.open_interest_btc);
        for observation in snapshot.venue_open_interest {
            metrics::gauge!(
                "aggregate_open_interest_btc",
                "venue" => observation.venue.as_str()
            )
            .set(observation.value_btc);
            metrics::gauge!(
                "aggregate_open_interest_age_seconds",
                "venue" => observation.venue.as_str()
            )
            .set(
                observation
                    .age_ms
                    .map_or(-1.0, |age_ms| age_ms as f64 / 1_000.0),
            );
            metrics::gauge!(
                "aggregate_open_interest_fresh",
                "venue" => observation.venue.as_str()
            )
            .set(if observation.fresh { 1.0 } else { 0.0 });
        }
        metrics::gauge!("aggregate_spot_vwap").set(snapshot.spot_vwap);
        metrics::gauge!("aggregate_perpetual_price").set(snapshot.oi_weighted_perp_price);
        metrics::gauge!("aggregate_premium_basis_points").set(snapshot.premium_basis_bps);
        if !announced {
            info!(
                spot_venues = snapshot.spot_venue_count,
                perp_venues = snapshot.perp_venue_count,
                open_interest_venues = snapshot.open_interest_venue_count,
                "Aggregate BTC indicators are live"
            );
            announced = true;
        }

        let candle_open_time = (now / 60_000) * 60;
        let oi_changed = last_open_interest
            .is_none_or(|previous| (previous - snapshot.open_interest_btc).abs() > 0.000_001);
        if oi_changed {
            {
                let mut builder = ctx.builder.lock().await;
                builder.update_open_interest(snapshot.open_interest_btc);
            }
            {
                let mut buffer = ctx.buffer.lock().await;
                buffer
                    .update_open_interest_for_candle(candle_open_time, snapshot.open_interest_btc);
            }
            let message = WebSocketMessage::OpenInterestUpdate {
                time: super::binance::wire_time(candle_open_time),
                value: snapshot.open_interest_btc,
            };
            if let Ok(json) = message.to_json() {
                let _ = ctx.live_tx.send(json);
            }
            last_open_interest = Some(snapshot.open_interest_btc);
        }

        let profile_snapshot = {
            let mut profile = ctx.open_interest_profile.lock().await;
            if last_profile_venue_mask != Some(snapshot.profile_venue_mask) {
                let _ = profile.rebase(snapshot.profile_open_interest_btc, now);
                last_profile_venue_mask = Some(snapshot.profile_venue_mask);
                None
            } else {
                profile
                    .observe(
                        snapshot.oi_weighted_perp_price,
                        snapshot.profile_open_interest_btc,
                        now,
                    )
                    .then(|| profile.snapshot())
            }
        };
        if let Some(profile) = profile_snapshot {
            let message = WebSocketMessage::OpenInterestProfileUpdate { profile };
            if let Ok(json) = message.to_json() {
                let _ = ctx.live_tx.send(json);
            }
        }

        let premium = {
            let mut buffer = ctx.buffer.lock().await;
            buffer.update_usd_premium_for_candle(
                candle_open_time,
                snapshot.premium_basis_bps,
                snapshot.oi_weighted_perp_price,
                snapshot.spot_vwap,
            )
        };
        if let Some(premium) = premium {
            let message = WebSocketMessage::PremiumUpdate {
                time: super::binance::wire_time(candle_open_time),
                basis_bps: premium.basis_bps,
                perp_price: premium.perp_price,
                spot_price: premium.spot_price,
            };
            if let Ok(json) = message.to_json() {
                let _ = ctx.live_tx.send(json);
            }
        }

        let current = {
            let builder = ctx.builder.lock().await;
            builder.get_current_candle_data()
        };
        if let Some(current) = current {
            let message = WebSocketMessage::CvdUpdate {
                time: super::binance::wire_time(current.candle_open_time),
                perp_cvd: current.cumulative_perp_volume_delta,
                spot_cvd: current.cumulative_spot_volume_delta,
            };
            if let Ok(json) = message.to_json() {
                let _ = ctx.live_tx.send(json);
            }
        }
    }
}

fn parse_text(adapter: Adapter, value: &Value, hyperliquid_spot: &str) -> ParsedUpdates {
    match adapter {
        Adapter::BybitSpot => parse_bybit(value, MarketKind::Spot),
        Adapter::BybitPerpetual => parse_bybit(value, MarketKind::Perpetual),
        Adapter::Okx => parse_okx(value),
        Adapter::Bitget => parse_bitget(value),
        Adapter::MexcPerpetual => parse_mexc_perpetual(value),
        Adapter::Hyperliquid => parse_hyperliquid(value, hyperliquid_spot),
        Adapter::MexcSpot => ParsedUpdates::default(),
    }
}

fn parse_bybit(value: &Value, market: MarketKind) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let topic = value
        .get("topic")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if topic.starts_with("publicTrade.") {
        let Some(items) = value.get("data").and_then(Value::as_array) else {
            return updates;
        };
        for item in items {
            if let Some(trade) = normalized_trade(
                Venue::Bybit,
                market,
                field_f64(item, "p"),
                field_f64(item, "v"),
                item.get("S").and_then(Value::as_str) == Some("Buy"),
                field_u64(item, "T"),
            ) {
                updates.trades.push(trade);
            }
        }
    } else if topic.starts_with("tickers.") && matches!(market, MarketKind::Perpetual) {
        let data = value.get("data").unwrap_or(&Value::Null);
        let timestamp = field_u64(value, "ts").or_else(|| field_u64(data, "ts"));
        if let (Some(oi), Some(timestamp)) = (field_f64(data, "openInterest"), timestamp) {
            updates.open_interest.push((Venue::Bybit, oi, timestamp));
        }
        if let (Some(price), Some(timestamp)) = (field_f64(data, "lastPrice"), timestamp) {
            updates
                .perpetual_prices
                .push((Venue::Bybit, price, timestamp));
        }
    }
    updates
}

fn parse_okx(value: &Value) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .pointer("/arg/channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inst_id = value
        .pointer("/arg/instId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return updates;
    };
    for item in items {
        if channel == "trades" {
            let market = if inst_id.ends_with("-SWAP") {
                MarketKind::Perpetual
            } else {
                MarketKind::Spot
            };
            let quantity = field_f64(item, "sz").map(|size| {
                if matches!(market, MarketKind::Perpetual) {
                    size * OKX_BTC_USDT_SWAP_CONTRACT_BTC
                } else {
                    size
                }
            });
            if let Some(trade) = normalized_trade(
                Venue::Okx,
                market,
                field_f64(item, "px"),
                quantity,
                item.get("side").and_then(Value::as_str) == Some("buy"),
                field_u64(item, "ts"),
            ) {
                updates.trades.push(trade);
            }
        } else if channel == "open-interest" {
            if let (Some(oi), Some(timestamp)) = (field_f64(item, "oiCcy"), field_u64(item, "ts")) {
                updates.open_interest.push((Venue::Okx, oi, timestamp));
            }
        }
    }
    updates
}

fn parse_bitget(value: &Value) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .pointer("/arg/channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inst_type = value
        .pointer("/arg/instType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(items) = value.get("data").and_then(Value::as_array) else {
        return updates;
    };
    for item in items {
        if channel == "trade" {
            let market = if inst_type.eq_ignore_ascii_case("SPOT") {
                MarketKind::Spot
            } else {
                MarketKind::Perpetual
            };
            if let Some(trade) = normalized_trade(
                Venue::Bitget,
                market,
                field_f64_any(item, &["price", "p"]),
                field_f64_any(item, &["size", "v"]),
                field_str_any(item, &["side", "S"])
                    .is_some_and(|side| side.eq_ignore_ascii_case("buy")),
                field_u64_any(item, &["ts", "T"]),
            ) {
                updates.trades.push(trade);
            }
        } else if channel == "ticker" {
            let timestamp = field_u64(item, "ts").or_else(|| field_u64(value, "ts"));
            if let (Some(oi), Some(timestamp)) = (field_f64(item, "holdingAmount"), timestamp) {
                updates.open_interest.push((Venue::Bitget, oi, timestamp));
            }
            if let (Some(price), Some(timestamp)) = (field_f64(item, "lastPr"), timestamp) {
                updates
                    .perpetual_prices
                    .push((Venue::Bitget, price, timestamp));
            }
        }
    }
    updates
}

fn parse_mexc_perpetual(value: &Value) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let data = value.get("data").unwrap_or(&Value::Null);
    if channel == "push.deal" {
        let quantity = field_f64(data, "v").map(|size| size * MEXC_BTC_USDT_CONTRACT_BTC);
        if let Some(trade) = normalized_trade(
            Venue::Mexc,
            MarketKind::Perpetual,
            field_f64(data, "p"),
            quantity,
            field_u64(data, "T") == Some(1),
            field_u64(data, "t").or_else(|| field_u64(value, "ts")),
        ) {
            updates.trades.push(trade);
        }
    } else if channel == "push.ticker" {
        let timestamp = field_u64(data, "timestamp").or_else(|| field_u64(value, "ts"));
        if let (Some(contracts), Some(timestamp)) = (field_f64(data, "holdVol"), timestamp) {
            updates.open_interest.push((
                Venue::Mexc,
                contracts * MEXC_BTC_USDT_CONTRACT_BTC,
                timestamp,
            ));
        }
        if let (Some(price), Some(timestamp)) = (field_f64(data, "lastPrice"), timestamp) {
            updates
                .perpetual_prices
                .push((Venue::Mexc, price, timestamp));
        }
    }
    updates
}

fn parse_hyperliquid(value: &Value, spot_coin: &str) -> ParsedUpdates {
    let mut updates = ParsedUpdates::default();
    let channel = value
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if channel == "trades" {
        let Some(items) = value.get("data").and_then(Value::as_array) else {
            return updates;
        };
        for item in items {
            let coin = item.get("coin").and_then(Value::as_str).unwrap_or_default();
            let market = if coin == spot_coin {
                MarketKind::Spot
            } else if coin == "BTC" {
                MarketKind::Perpetual
            } else {
                continue;
            };
            if let Some(trade) = normalized_trade(
                Venue::Hyperliquid,
                market,
                field_f64(item, "px"),
                field_f64(item, "sz"),
                item.get("side").and_then(Value::as_str) == Some("B"),
                field_u64(item, "time"),
            ) {
                updates.trades.push(trade);
            }
        }
    } else if channel == "activeAssetCtx" {
        let data = value.get("data").unwrap_or(&Value::Null);
        if data.get("coin").and_then(Value::as_str) != Some("BTC") {
            return updates;
        }
        let ctx = data.get("ctx").unwrap_or(&Value::Null);
        let timestamp = field_u64(value, "time")
            .or_else(|| field_u64(data, "time"))
            .unwrap_or_else(current_unix_time);
        if let Some(oi) = field_f64(ctx, "openInterest") {
            updates
                .open_interest
                .push((Venue::Hyperliquid, oi, timestamp));
        }
        if let Some(price) = field_f64(ctx, "markPx").or_else(|| field_f64(ctx, "midPx")) {
            updates
                .perpetual_prices
                .push((Venue::Hyperliquid, price, timestamp));
        }
    }
    updates
}

fn normalized_trade(
    venue: Venue,
    market: MarketKind,
    price: Option<f64>,
    quantity_btc: Option<f64>,
    is_buy: bool,
    timestamp_ms: Option<u64>,
) -> Option<NormalizedTrade> {
    let trade = NormalizedTrade {
        venue,
        market,
        price: price?,
        quantity_btc: quantity_btc?,
        is_buy,
        timestamp_ms: timestamp_ms?,
    };
    trade.is_valid().then_some(trade)
}

fn field_str_any<'a>(value: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields
        .iter()
        .find_map(|field| value.get(*field).and_then(Value::as_str))
}

fn field_f64(value: &Value, field: &str) -> Option<f64> {
    value.get(field).and_then(value_f64)
}

fn field_f64_any(value: &Value, fields: &[&str]) -> Option<f64> {
    fields.iter().find_map(|field| field_f64(value, field))
}

fn value_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn field_u64(value: &Value, field: &str) -> Option<u64> {
    value.get(field).and_then(value_u64)
}

fn field_u64_any(value: &Value, fields: &[&str]) -> Option<u64> {
    fields.iter().find_map(|field| field_u64(value, field))
}

fn value_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

async fn resolve_hyperliquid_btc_spot(ctx: &BinanceContext) -> String {
    let fallback = ctx.aggregation.hyperliquid_btc_spot_coin.clone();
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            warn!(%error, %fallback, "could not build Hyperliquid metadata client; using configured BTC spot fallback");
            return fallback;
        }
    };
    let response = match client
        .post(&ctx.aggregation.hyperliquid_api_url)
        .json(&json!({"type":"spotMeta"}))
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            warn!(%error, %fallback, "Hyperliquid spot metadata unavailable; using configured BTC spot fallback");
            return fallback;
        }
    };
    let metadata = match response.json::<Value>().await {
        Ok(metadata) => metadata,
        Err(error) => {
            warn!(%error, %fallback, "invalid Hyperliquid spot metadata; using configured BTC spot fallback");
            return fallback;
        }
    };
    let Some(spot_coin) = hyperliquid_btc_spot_coin(&metadata) else {
        warn!(%fallback, "Hyperliquid BTC/USDC market missing from metadata; using configured fallback");
        return fallback;
    };
    info!(%spot_coin, "resolved Hyperliquid BTC spot market");
    spot_coin
}

fn hyperliquid_btc_spot_coin(metadata: &Value) -> Option<String> {
    let tokens = metadata.get("tokens").and_then(Value::as_array)?;
    let quote_index = tokens.iter().find_map(|token| {
        (token.get("name").and_then(Value::as_str) == Some("USDC"))
            .then(|| token.get("index").and_then(Value::as_u64))
            .flatten()
    })?;
    // Hyperliquid's UI maps BTC to UBTC on HyperCore. Prefer that exact L1 token and retain BTC
    // only as a compatibility fallback should the venue rename the canonical token.
    let token_index = ["UBTC", "BTC"].into_iter().find_map(|candidate| {
        tokens.iter().find_map(|token| {
            (token.get("name").and_then(Value::as_str) == Some(candidate))
                .then(|| token.get("index").and_then(Value::as_u64))
                .flatten()
        })
    })?;
    metadata
        .get("universe")
        .and_then(Value::as_array)
        .and_then(|universe| {
            universe.iter().find_map(|market| {
                let market_tokens = market.get("tokens")?.as_array()?;
                (market_tokens.first().and_then(Value::as_u64) == Some(token_index)
                    && market_tokens.get(1).and_then(Value::as_u64) == Some(quote_index))
                .then(|| {
                    market
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .flatten()
            })
        })
}

fn shutdown_requested(receiver: &watch::Receiver<bool>) -> bool {
    *receiver.borrow()
}

// Minimal protobuf decoder for MEXC's PushDataV3ApiWrapper.publicAggreDeals field (314).
fn decode_mexc_spot(bytes: &[u8]) -> Result<ParsedUpdates, String> {
    let mut cursor = 0usize;
    let mut payload = None;
    while cursor < bytes.len() {
        let key = read_varint(bytes, &mut cursor)?;
        let field = key >> 3;
        let wire = key & 7;
        if field == 314 && wire == 2 {
            payload = Some(read_length_delimited(bytes, &mut cursor)?);
        } else {
            skip_wire(bytes, &mut cursor, wire)?;
        }
    }
    let Some(payload) = payload else {
        return Ok(ParsedUpdates::default());
    };
    let mut updates = ParsedUpdates::default();
    let mut payload_cursor = 0usize;
    while payload_cursor < payload.len() {
        let key = read_varint(payload, &mut payload_cursor)?;
        let field = key >> 3;
        let wire = key & 7;
        if field == 1 && wire == 2 {
            let item = read_length_delimited(payload, &mut payload_cursor)?;
            if let Some(trade) = decode_mexc_spot_item(item)? {
                updates.trades.push(trade);
            }
        } else {
            skip_wire(payload, &mut payload_cursor, wire)?;
        }
    }
    Ok(updates)
}

fn decode_mexc_spot_item(bytes: &[u8]) -> Result<Option<NormalizedTrade>, String> {
    let mut cursor = 0usize;
    let mut price = None;
    let mut quantity = None;
    let mut trade_type = None;
    let mut timestamp = None;
    while cursor < bytes.len() {
        let key = read_varint(bytes, &mut cursor)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 2) => {
                price = std::str::from_utf8(read_length_delimited(bytes, &mut cursor)?)
                    .ok()
                    .and_then(|value| value.parse().ok())
            }
            (2, 2) => {
                quantity = std::str::from_utf8(read_length_delimited(bytes, &mut cursor)?)
                    .ok()
                    .and_then(|value| value.parse().ok())
            }
            (3, 0) => trade_type = Some(read_varint(bytes, &mut cursor)?),
            (4, 0) => timestamp = Some(read_varint(bytes, &mut cursor)?),
            _ => skip_wire(bytes, &mut cursor, wire)?,
        }
    }
    Ok(normalized_trade(
        Venue::Mexc,
        MarketKind::Spot,
        price,
        quantity,
        trade_type == Some(1),
        timestamp,
    ))
}

fn read_varint(bytes: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let mut value = 0u64;
    for shift in (0..=63).step_by(7) {
        let byte = *bytes
            .get(*cursor)
            .ok_or_else(|| "truncated varint".to_string())?;
        *cursor += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("protobuf varint overflow".to_string())
}

fn read_length_delimited<'a>(bytes: &'a [u8], cursor: &mut usize) -> Result<&'a [u8], String> {
    let length = usize::try_from(read_varint(bytes, cursor)?)
        .map_err(|_| "protobuf length overflow".to_string())?;
    let end = cursor
        .checked_add(length)
        .ok_or_else(|| "protobuf length overflow".to_string())?;
    let value = bytes
        .get(*cursor..end)
        .ok_or_else(|| "truncated length-delimited field".to_string())?;
    *cursor = end;
    Ok(value)
}

fn skip_wire(bytes: &[u8], cursor: &mut usize, wire: u64) -> Result<(), String> {
    match wire {
        0 => {
            let _ = read_varint(bytes, cursor)?;
        }
        1 => {
            *cursor = (*cursor)
                .checked_add(8)
                .ok_or_else(|| "overflow".to_string())?
        }
        2 => {
            let _ = read_length_delimited(bytes, cursor)?;
        }
        5 => {
            *cursor = (*cursor)
                .checked_add(4)
                .ok_or_else(|| "overflow".to_string())?
        }
        _ => return Err(format!("unsupported protobuf wire type {wire}")),
    }
    if *cursor > bytes.len() {
        return Err("truncated protobuf field".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bybit_public_trade_and_ticker() {
        let trades = parse_bybit(
            &json!({"topic":"publicTrade.BTCUSDT","data":[{"p":"100","v":"0.5","S":"Sell","T":1234}]}),
            MarketKind::Spot,
        );
        assert_eq!(trades.trades.len(), 1);
        assert!(!trades.trades[0].is_buy);
        let ticker = parse_bybit(
            &json!({"topic":"tickers.BTCUSDT","ts":1234,"data":{"lastPrice":"101","openInterest":"12.5"}}),
            MarketKind::Perpetual,
        );
        assert_eq!(ticker.open_interest[0].1, 12.5);
        assert_eq!(ticker.perpetual_prices[0].1, 101.0);
    }

    #[test]
    fn normalizes_okx_and_mexc_contract_sizes_to_btc() {
        let okx = parse_okx(&json!({
            "arg":{"channel":"trades","instId":"BTC-USDT-SWAP"},
            "data":[{"px":"100","sz":"5","side":"buy","ts":"1234"}]
        }));
        assert_eq!(okx.trades[0].quantity_btc, 0.05);
        let mexc = parse_mexc_perpetual(&json!({
            "channel":"push.ticker","data":{"holdVol":50000,"lastPrice":100,"timestamp":1234}
        }));
        assert_eq!(mexc.open_interest[0].1, 5.0);
    }

    #[test]
    fn parses_bitget_classic_trade_shape() {
        let updates = parse_bitget(&json!({
            "arg":{"channel":"trade","instType":"SPOT"},
            "data":[{"price":"100","size":"0.2","side":"buy","ts":"1234"}]
        }));
        assert_eq!(updates.trades.len(), 1);
        assert!(updates.trades[0].is_buy);
    }

    #[test]
    fn decodes_mexc_spot_wrapper_fixture() {
        // Wrapper field 314 -> deals field 1 -> one item with price, quantity, type and time.
        let item = [
            0x0a, 0x03, b'1', b'0', b'0', 0x12, 0x03, b'0', b'.', b'5', 0x18, 0x01, 0x20, 0xd2,
            0x09,
        ];
        let mut deals = vec![0x0a, item.len() as u8];
        deals.extend(item);
        let mut wrapper = vec![0xd2, 0x13, deals.len() as u8];
        wrapper.extend(deals);
        let updates = decode_mexc_spot(&wrapper).expect("decode fixture");
        assert_eq!(updates.trades.len(), 1);
        assert_eq!(updates.trades[0].price, 100.0);
        assert_eq!(updates.trades[0].quantity_btc, 0.5);
        assert_eq!(updates.trades[0].timestamp_ms, 1234);
    }

    #[test]
    fn resolves_hyperliquid_ubtc_usdc_instead_of_hype_fallback() {
        let metadata = json!({
            "tokens": [
                {"name":"USDC","index":0},
                {"name":"HYPE","index":150},
                {"name":"UBTC","index":197}
            ],
            "universe": [
                {"name":"@107","tokens":[150,0]},
                {"name":"@142","tokens":[197,0]}
            ]
        });
        assert_eq!(
            hyperliquid_btc_spot_coin(&metadata).as_deref(),
            Some("@142")
        );
    }

    #[test]
    fn venue_rate_policies_respect_documented_connection_and_heartbeat_limits() {
        let hyperliquid = Adapter::Hyperliquid.rate_policy();
        assert!(hyperliquid.min_reconnect_delay_ms >= 2_000);
        assert!(hyperliquid.heartbeat_secs < 60);
        assert!(hyperliquid.silence_timeout_secs <= 60);

        let bitget = Adapter::Bitget.rate_policy();
        assert!(bitget.heartbeat_secs <= 30);
        assert_eq!(subscriptions(Adapter::Bitget, "").len(), 1);

        for adapter in Adapter::ALL {
            assert!(adapter.rate_policy().min_reconnect_delay_ms > 0);
            assert!(adapter.rate_policy().heartbeat_secs > 0);
            assert!(
                adapter.rate_policy().silence_timeout_secs > adapter.rate_policy().heartbeat_secs
            );
        }
    }

    #[test]
    fn exchange_control_failures_force_a_reconnect() {
        assert!(exchange_control_error(&json!({
            "event":"error","code":"60012","msg":"invalid request"
        }))
        .is_some());
        assert!(exchange_control_error(&json!({
            "success":false,"ret_msg":"topic not found","op":"subscribe"
        }))
        .is_some());
        assert!(exchange_control_error(&json!({
            "channel":"subscriptionResponse","data":{"type":"trades"}
        }))
        .is_none());
    }
}
