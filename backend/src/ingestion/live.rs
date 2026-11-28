use crate::domain::Instrument;
#[cfg(test)]
use crate::exchanges::hyperliquid::hyperliquid_spot_coin;
use crate::exchanges::{
    bybit::parse_bybit,
    hyperliquid::{parse_hyperliquid, resolve_hyperliquid_spot},
    okx::parse_okx,
    ParsedUpdates,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use tracing::{debug, info, warn};

use crate::api::protocol::WebSocketMessage;
use crate::app::market::MarketContext;
use crate::domain::time::current_unix_time;
use crate::ingestion::aggregation::{MarketKind, Venue};

#[derive(Debug, Clone, Copy)]
enum Adapter {
    BybitSpot,
    BybitPerpetual,
    Okx,
    Hyperliquid,
    CoinbaseSpot,
    CoinbasePerpetual,
    KrakenSpot,
    KrakenPerpetual,
}

#[derive(Debug, Clone, Copy)]
struct AdapterRatePolicy {
    /// Venue-specific floor for connection attempts. The shared exponential backoff can be slower.
    min_reconnect_delay_ms: u64,
    heartbeat_secs: u64,
    silence_timeout_secs: u64,
}

impl Adapter {
    const ALL: [Self; 8] = [
        Self::BybitSpot,
        Self::BybitPerpetual,
        Self::Okx,
        Self::Hyperliquid,
        Self::CoinbaseSpot,
        Self::CoinbasePerpetual,
        Self::KrakenSpot,
        Self::KrakenPerpetual,
    ];

    fn feeds(self) -> Vec<(Venue, MarketKind)> {
        match self {
            Self::BybitSpot => vec![(Venue::Bybit, MarketKind::Spot)],
            Self::BybitPerpetual => vec![(Venue::Bybit, MarketKind::Perpetual)],
            Self::CoinbaseSpot => vec![(Venue::Coinbase, MarketKind::Spot)],
            Self::CoinbasePerpetual => vec![(Venue::Coinbase, MarketKind::Perpetual)],
            Self::KrakenSpot => vec![(Venue::Kraken, MarketKind::Spot)],
            Self::KrakenPerpetual => vec![(Venue::Kraken, MarketKind::Perpetual)],
            Self::Okx => vec![
                (Venue::Okx, MarketKind::Spot),
                (Venue::Okx, MarketKind::Perpetual),
            ],
            Self::Hyperliquid => vec![
                (Venue::Hyperliquid, MarketKind::Spot),
                (Venue::Hyperliquid, MarketKind::Perpetual),
            ],
        }
    }
    async fn disconnected(self, ctx: &MarketContext) {
        let now = current_unix_time();
        for (venue, market) in self.feeds() {
            if !crate::research::record(
                ctx,
                crate::storage::journal::Event::Feed {
                    venue,
                    market,
                    status: "disconnected".into(),
                },
                now,
            )
            .await
            {
                return;
            }
            ctx.state
                .builder
                .lock()
                .await
                .feeds
                .disconnected(venue, market, now);
        }
    }
    async fn heartbeat(self, ctx: &MarketContext) {
        let mut builder = ctx.state.builder.lock().await;
        for (venue, market) in self.feeds() {
            builder.feeds.heartbeat(venue, market, current_unix_time());
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::CoinbaseSpot => "coinbase_spot",
            Self::CoinbasePerpetual => "deribit",
            Self::KrakenSpot => "kraken_spot",
            Self::KrakenPerpetual => "kraken_perp",
            Self::BybitSpot => "bybit_spot",
            Self::BybitPerpetual => "bybit_perpetual",
            Self::Okx => "okx",
            Self::Hyperliquid => "hyperliquid",
        }
    }

    const fn venue(self) -> &'static str {
        match self {
            Self::CoinbaseSpot | Self::CoinbasePerpetual => "coinbase",
            Self::KrakenSpot | Self::KrakenPerpetual => "kraken",
            Self::BybitSpot | Self::BybitPerpetual => "bybit",
            Self::Okx => "okx",
            Self::Hyperliquid => "hyperliquid",
        }
    }

    const fn market(self) -> &'static str {
        match self {
            Self::BybitSpot | Self::CoinbaseSpot | Self::KrakenSpot => "spot",
            Self::BybitPerpetual | Self::CoinbasePerpetual | Self::KrakenPerpetual => "perpetual",
            Self::Okx | Self::Hyperliquid => "spot_perpetual",
        }
    }

    fn url(self, ctx: &MarketContext) -> &str {
        match self {
            Self::BybitSpot => &ctx.aggregation.bybit_spot_ws_url,
            Self::BybitPerpetual => &ctx.aggregation.bybit_perp_ws_url,
            Self::CoinbaseSpot => &ctx.aggregation.coinbase_spot_ws_url,
            Self::CoinbasePerpetual => &ctx.aggregation.deribit_ws_url,
            Self::KrakenSpot => &ctx.aggregation.kraken_spot_ws_url,
            Self::KrakenPerpetual => &ctx.aggregation.kraken_perp_ws_url,
            Self::Okx => &ctx.aggregation.okx_ws_url,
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
            Self::Okx
            | Self::CoinbaseSpot
            | Self::CoinbasePerpetual
            | Self::KrakenSpot
            | Self::KrakenPerpetual => AdapterRatePolicy {
                min_reconnect_delay_ms: 1_000,
                heartbeat_secs: 20,
                silence_timeout_secs: 60,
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

/// Run all non-Binance public feeds and publish the normalized aggregate once per configured tick.
pub async fn start_aggregate_streams(ctx: Arc<MarketContext>) {
    debug!(
        symbol = %ctx.binance.symbol,
        venues = "binance,bybit,okx,hyperliquid,coinbase,kraken",
        "Starting aggregate market-data streams"
    );

    for adapter in Adapter::ALL {
        ctx.session
            .tasks
            .service(adapter.name(), run_adapter_forever(ctx.clone(), adapter));
    }
    ctx.session
        .tasks
        .service("aggregate publisher", run_aggregate_publisher(ctx.clone()));
    ctx.session
        .tasks
        .service("funding", super::funding::start(ctx.clone()));
    crate::app::lifecycle::wait_for_shutdown(&mut ctx.session.shutdown_rx.clone()).await;
}

async fn run_adapter_forever(ctx: Arc<MarketContext>, adapter: Adapter) {
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    // Hyperliquid spot metadata has REST weight 20. Resolve once per process, not per reconnect.
    let hyperliquid_spot = if matches!(adapter, Adapter::Hyperliquid) {
        loop {
            let coin = resolve_hyperliquid_spot(ctx.binance.instrument(), &ctx.aggregation).await;
            if !coin.is_empty() {
                break coin;
            }
            tokio::select! {
                _ = shutdown_rx.changed() => return,
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            }
        }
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
        let result =
            run_adapter_connection(&ctx, adapter, &hyperliquid_spot, &mut shutdown_rx).await;
        adapter.disconnected(&ctx).await;
        if shutdown_requested(&shutdown_rx) {
            break;
        }
        let stable = connected_at.elapsed()
            >= Duration::from_secs(ctx.aggregation.reconnect_reset_after_secs);
        if stable {
            reconnect_delay_ms = base_delay_ms;
        }
        if let Err(error) = result {
            warn!(event = "feed.disconnected", symbol = %ctx.binance.symbol, venue = adapter.venue(), market = adapter.market(), feed = "market_data", retry_ms = reconnect_delay_ms, %error, "market-data stream disconnected");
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
    ctx: &Arc<MarketContext>,
    adapter: Adapter,
    hyperliquid_spot: &str,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let contract_base = if matches!(adapter, Adapter::Okx) {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        crate::exchanges::okx::contract_size(ctx.binance.instrument(), &client).await?
    } else {
        1.0
    };
    let connected = tokio::time::timeout(Duration::from_secs(15), connect_async(adapter.url(ctx)))
        .await
        .map_err(|_| "connection timed out".to_string())?
        .map_err(|error| error.to_string())?;
    let (mut socket, _) = connected;
    for subscription in subscriptions(ctx.binance.instrument(), adapter, hyperliquid_spot) {
        socket
            .send(Message::Text(subscription.to_string().into()))
            .await
            .map_err(|error| error.to_string())?;
    }
    info!(
        event = "feed.connected", symbol = %ctx.binance.symbol,
        venue = adapter.venue(), market = adapter.market(), feed = "market_data",
        "market-data stream connected"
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
                        let received_at = current_unix_time();
                        last_received = Instant::now();
                        adapter.heartbeat(ctx).await;
                        ctx.metrics.record_ws_message(adapter.name());
                        if text.as_str() == "pong" {
                            continue;
                        }
                        match serde_json::from_str::<Value>(&text) {
                            Ok(value) => {
                                if let Some(error) = exchange_control_error(&value) {
                                    return Err(error);
                                }
                                if let Some((venue, market)) = acknowledged_trade_feed(ctx.binance.instrument(), adapter, &value) {
                                    let event = crate::storage::journal::Event::Feed {venue, market, status: "subscribed".into()};
                                    if !crate::research::record(ctx,event,received_at).await { return Err("could not journal subscription".into()); }
                                    ctx.state.builder.lock().await.feeds.connected(venue,market,received_at);
                                }
                                apply_updates(ctx, parse_text(ctx.binance.instrument(), adapter, &value, hyperliquid_spot, contract_base), received_at).await;
                            }
                            Err(error) => {
                                ctx.metrics.record_ws_error(adapter.name(), "invalid_json");
                                return Err(format!("invalid aggregate JSON frame: {error}"));
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_received = Instant::now();
                        adapter.heartbeat(ctx).await;
                        socket.send(Message::Pong(payload)).await.map_err(|error| error.to_string())?;
                    }
                    Some(Ok(Message::Pong(_))) => { last_received = Instant::now(); adapter.heartbeat(ctx).await; },
                    Some(Ok(Message::Close(frame))) => return Err(format!("closed: {frame:?}")),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error.to_string()),
                    None => return Err("stream ended".to_string()),
                }
            }
        }
    }
}

fn subscriptions(instrument: Instrument, adapter: Adapter, hyperliquid_spot: &str) -> Vec<Value> {
    match adapter {
        Adapter::BybitSpot => {
            vec![json!({"op":"subscribe","args":[format!("publicTrade.{}", instrument.symbol())]})]
        }
        Adapter::BybitPerpetual => vec![json!({
            "op":"subscribe",
            "args":[format!("publicTrade.{}", instrument.symbol()),format!("tickers.{}", instrument.symbol())]
        })],
        Adapter::Okx => vec![json!({
            "op":"subscribe",
            "args":[
                {"channel":"trades","instId":instrument.okx_spot()},
                {"channel":"trades","instId":instrument.okx_perp()},
                {"channel":"open-interest","instId":instrument.okx_perp()}
            ]
        })],
        Adapter::CoinbaseSpot => vec![
            json!({"type":"subscribe","product_ids":[instrument.coinbase_spot()],"channels":["matches","heartbeat"]}),
        ],
        Adapter::CoinbasePerpetual => vec![crate::exchanges::coinbase::subscribe_perp(instrument)],
        Adapter::KrakenSpot => vec![crate::exchanges::kraken::subscribe(
            instrument,
            MarketKind::Spot,
        )],
        Adapter::KrakenPerpetual => vec![crate::exchanges::kraken::subscribe(
            instrument,
            MarketKind::Perpetual,
        )],
        Adapter::Hyperliquid => vec![
            json!({"method":"subscribe","subscription":{"type":"trades","coin":instrument.base()}}),
            json!({"method":"subscribe","subscription":{"type":"activeAssetCtx","coin":instrument.base()}}),
            json!({"method":"subscribe","subscription":{"type":"trades","coin":hyperliquid_spot}}),
        ],
    }
}

// Acknowledgements allow a quiet instrument to record an observed zero before its first print.
fn acknowledged_trade_feed(
    instrument: Instrument,
    adapter: Adapter,
    value: &Value,
) -> Option<(Venue, MarketKind)> {
    match adapter {
        Adapter::CoinbaseSpot
            if value["type"] == "subscriptions"
                && value["channels"].as_array()?.iter().any(|channel| {
                    channel["name"] == "matches"
                        && channel["product_ids"].as_array().is_some_and(|ids| {
                            ids.iter().any(|id| id == instrument.coinbase_spot())
                        })
                }) =>
        {
            Some((Venue::Coinbase, MarketKind::Spot))
        }
        Adapter::CoinbasePerpetual
            if value["id"] == 1
                && value["result"]
                    .as_array()?
                    .iter()
                    .any(|v| v == &format!("trades.{}.100ms", instrument.deribit_perp())) =>
        {
            Some((Venue::Coinbase, MarketKind::Perpetual))
        }
        Adapter::KrakenSpot | Adapter::KrakenPerpetual
            if value["method"] == "subscribe"
                && value["success"] == true
                && value["result"]["channel"] == "trade" =>
        {
            let (symbol, market) = if matches!(adapter, Adapter::KrakenSpot) {
                (instrument.kraken_spot(), MarketKind::Spot)
            } else {
                (instrument.kraken_perp(), MarketKind::Perpetual)
            };
            (value["result"]["symbol"] == symbol).then_some((Venue::Kraken, market))
        }
        _ => None,
    }
}

fn heartbeat_message(adapter: Adapter) -> Message {
    let value = match adapter {
        Adapter::BybitSpot | Adapter::BybitPerpetual => json!({"op":"ping"}).to_string(),
        Adapter::CoinbaseSpot | Adapter::CoinbasePerpetual => {
            return Message::Ping(Default::default())
        }
        Adapter::KrakenSpot | Adapter::KrakenPerpetual => json!({"method":"ping"}).to_string(),
        Adapter::Okx => "ping".to_string(),
        Adapter::Hyperliquid => json!({"method":"ping"}).to_string(),
    };
    Message::Text(value.into())
}

fn exchange_control_error(value: &Value) -> Option<String> {
    let event = value.get("event").and_then(Value::as_str);
    let channel = value.get("channel").and_then(Value::as_str);
    let failed = value.get("success").and_then(Value::as_bool) == Some(false)
        || event == Some("error")
        || value["type"] == "error"
        || value.get("error").is_some_and(|v| !v.is_null())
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

pub(super) async fn apply_updates(ctx: &MarketContext, updates: ParsedUpdates, received_at: u64) {
    if !updates.gaps.is_empty() {
        let now = current_unix_time();
        for (venue, market) in &updates.gaps {
            if !crate::research::record(
                ctx,
                crate::storage::journal::Event::Feed {
                    venue: *venue,
                    market: *market,
                    status: "invalid_batch".into(),
                },
                received_at,
            )
            .await
            {
                return;
            }
            ctx.state.builder.lock().await.feeds.gap(
                *venue,
                *market,
                now.saturating_sub(crate::indicators::trade_state::LATENESS_MS),
                now,
            );
        }
    }
    for trade in updates.trades {
        ingest_trade(ctx, trade, received_at).await;
    }
    if !updates.open_interest.is_empty() || !updates.perpetual_prices.is_empty() {
        let mut aggregate = ctx.session.market_aggregator.lock().await;
        for (venue, value, timestamp_ms) in updates.open_interest {
            if !crate::research::record(
                ctx,
                crate::storage::journal::Event::OpenInterest {
                    venue,
                    value_base: value,
                    exchange_time_ms: timestamp_ms,
                },
                received_at,
            )
            .await
            {
                return;
            }
            let accepted = aggregate.update_open_interest(venue, value, timestamp_ms);
            metrics::counter!(
                "aggregate_open_interest_updates_total", "symbol" => ctx.binance.symbol.clone(),
                "venue" => venue.as_str(),
                "status" => if accepted { "accepted" } else { "rejected" }
            )
            .increment(1);
        }
        for (venue, price, timestamp_ms) in updates.perpetual_prices {
            if !crate::research::record(
                ctx,
                crate::storage::journal::Event::PerpetualPrice {
                    venue,
                    price,
                    exchange_time_ms: timestamp_ms,
                },
                received_at,
            )
            .await
            {
                return;
            }
            let _ = aggregate.update_perpetual_price(venue, price, timestamp_ms);
        }
    }
}

async fn run_aggregate_publisher(ctx: Arc<MarketContext>) {
    let mut shutdown_rx = ctx.session.shutdown_rx.clone();
    let mut interval =
        tokio::time::interval(Duration::from_millis(ctx.aggregation.publish_interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_open_interest = None::<(u64, f64)>;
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
        publish_trade_minutes(&ctx, now).await;
        let snapshot = {
            let mut aggregate = ctx.session.market_aggregator.lock().await;
            for feed in aggregate.venue_health(now) {
                let healthy = feed.spot_fresh && feed.perpetual_fresh && feed.open_interest_fresh;
                ctx.health.update_component_with_metrics(
                    format!("market_{}", feed.venue.as_str()),
                    if healthy {
                        crate::health::HealthStatus::Healthy
                    } else {
                        crate::health::HealthStatus::Degraded
                    },
                    (!healthy).then(|| "missing or stale market observations".to_string()),
                    serde_json::to_value(feed).ok(),
                );
            }
            aggregate.snapshot(now)
        };
        let Some(snapshot) = snapshot else {
            continue;
        };
        metrics::gauge!("aggregate_venue_coverage", "symbol" => ctx.binance.symbol.clone(), "leg" => "perpetual")
            .set(snapshot.perp_venue_count as f64);
        metrics::gauge!("aggregate_venue_coverage", "symbol" => ctx.binance.symbol.clone(), "leg" => "open_interest")
            .set(snapshot.open_interest_venue_count as f64);
        metrics::gauge!("aggregate_open_interest_base", "symbol" => ctx.binance.symbol.clone(), "venue" => "all")
            .set(snapshot.open_interest_base);
        for observation in snapshot.venue_open_interest {
            metrics::gauge!(
                "aggregate_open_interest_base", "symbol" => ctx.binance.symbol.clone(),
                "venue" => observation.venue.as_str()
            )
            .set(observation.value_base);
            metrics::gauge!(
                "aggregate_open_interest_age_seconds", "symbol" => ctx.binance.symbol.clone(),
                "venue" => observation.venue.as_str()
            )
            .set(
                observation
                    .age_ms
                    .map_or(-1.0, |age_ms| age_ms as f64 / 1_000.0),
            );
            metrics::gauge!(
                "aggregate_open_interest_fresh", "symbol" => ctx.binance.symbol.clone(),
                "venue" => observation.venue.as_str()
            )
            .set(if observation.fresh { 1.0 } else { 0.0 });
        }
        metrics::gauge!("aggregate_perpetual_price", "symbol" => ctx.binance.symbol.clone())
            .set(snapshot.oi_weighted_perp_price);
        if !announced {
            info!(
                event = "market.ready", symbol = %ctx.binance.symbol,
                perp_venues = snapshot.perp_venue_count,
                open_interest_venues = snapshot.open_interest_venue_count,
                "aggregate indicators ready"
            );
            announced = true;
        }

        let candle_open_time_secs = (now / 60_000) * 60;
        let oi_changed = last_open_interest.is_none_or(|(minute, previous)| {
            minute != candle_open_time_secs
                || (previous - snapshot.open_interest_base).abs() > 0.000_001
        });
        if oi_changed {
            let _publication = ctx.state.research.publication.lock().await;
            let ohlc = ctx.state.builder.lock().await.update_open_interest(
                snapshot.open_interest_base,
                now,
                snapshot.open_interest_venue_count == Venue::ALL.len(),
            );
            if let Some(ohlc) = ohlc {
                ctx.state
                    .buffer
                    .lock()
                    .await
                    .update_open_interest_for_candle(candle_open_time_secs, ohlc);
                let rows = ctx
                    .state
                    .buffer
                    .lock()
                    .await
                    .range(candle_open_time_secs..candle_open_time_secs + 1);
                if crate::research::commit(&ctx, &rows, "live_open_interest")
                    .await
                    .is_none()
                {
                    return;
                }
                let message = WebSocketMessage::OpenInterestUpdate {
                    time: crate::domain::time::UnixSeconds(candle_open_time_secs).to_millis(),
                    value: snapshot.open_interest_base,
                    ohlc,
                };
                if let Ok(json) = message.to_json() {
                    let _ = ctx.publisher.live_tx.send(json);
                }
                last_open_interest = Some((candle_open_time_secs, snapshot.open_interest_base));
            }
        }

        let profile_snapshot = {
            let mut profile = ctx.state.open_interest_profile.lock().await;
            if last_profile_venue_mask != Some(snapshot.profile_venue_mask) {
                let _ = profile.rebase(snapshot.profile_open_interest_base, now);
                last_profile_venue_mask = Some(snapshot.profile_venue_mask);
                None
            } else {
                profile
                    .observe(
                        snapshot.oi_weighted_perp_price,
                        snapshot.profile_open_interest_base,
                        now,
                    )
                    .then(|| profile.snapshot())
            }
        };
        if let Some(profile) = profile_snapshot {
            let message = WebSocketMessage::OpenInterestProfileUpdate { profile };
            if let Ok(json) = message.to_json() {
                let _ = ctx.publisher.live_tx.send(json);
            }
        }
    }
}

fn parse_text(
    instrument: Instrument,
    adapter: Adapter,
    value: &Value,
    hyperliquid_spot: &str,
    contract_base: f64,
) -> ParsedUpdates {
    match adapter {
        Adapter::BybitSpot => parse_bybit(instrument, value, MarketKind::Spot),
        Adapter::BybitPerpetual => parse_bybit(instrument, value, MarketKind::Perpetual),
        Adapter::CoinbaseSpot => crate::exchanges::coinbase::spot(instrument, value),
        Adapter::CoinbasePerpetual => crate::exchanges::coinbase::perp(instrument, value),
        Adapter::KrakenSpot => {
            crate::exchanges::kraken::trades(instrument, value, MarketKind::Spot)
        }
        Adapter::KrakenPerpetual => {
            crate::exchanges::kraken::trades(instrument, value, MarketKind::Perpetual)
        }
        Adapter::Okx => parse_okx(instrument, value, contract_base),
        Adapter::Hyperliquid => parse_hyperliquid(instrument, value, hyperliquid_spot),
    }
}

fn shutdown_requested(receiver: &watch::Receiver<bool>) -> bool {
    *receiver.borrow()
}

pub(crate) async fn mark_trade_gap(ctx: &MarketContext, venue: Venue, market: MarketKind) {
    let now = current_unix_time();
    if !crate::research::record(
        ctx,
        crate::storage::journal::Event::Feed {
            venue,
            market,
            status: "gap".into(),
        },
        now,
    )
    .await
    {
        return;
    }
    ctx.state.builder.lock().await.feeds.gap(
        venue,
        market,
        now.saturating_sub(crate::indicators::trade_state::LATENESS_MS),
        now,
    );
}

/// All live venues use one identity/coverage/event-time path.
pub(crate) async fn ingest_trade(
    ctx: &MarketContext,
    trade: crate::domain::NormalizedTrade,
    received_at: u64,
) {
    if !trade.is_valid() {
        mark_trade_gap(ctx, trade.venue, trade.market).await;
        return;
    }
    if !crate::research::record(
        ctx,
        crate::storage::journal::Event::Trade {
            trade: trade.clone(),
        },
        received_at,
    )
    .await
    {
        return;
    }
    if ctx
        .state
        .builder
        .lock()
        .await
        .ingest(&trade, current_unix_time())
    {
        ctx.session
            .market_aggregator
            .lock()
            .await
            .record_trade(&trade);
    }
}

pub(crate) async fn publish_trade_minutes(ctx: &MarketContext, now: u64) {
    let _publication = ctx.state.research.publication.lock().await;
    let (rows, invalidated) = {
        let mut builder = ctx.state.builder.lock().await;
        let rows = builder.drain_updates(now);
        (rows, builder.feeds.take_invalidated())
    };
    let canonical = {
        let mut buffer = ctx.state.buffer.lock().await;
        let mut canonical = Vec::new();
        for time in invalidated {
            if buffer.invalidate_trade_coverage(time) {
                canonical.extend(buffer.range(time..time + 1));
            }
        }
        for row in rows {
            let time = row.candle_open_time_secs;
            buffer.push(row);
            canonical.extend(buffer.range(time..time + 1));
        }
        canonical
    };
    if crate::research::commit(ctx, &canonical, "live_trades")
        .await
        .is_none()
    {
        return;
    }
    for row in canonical {
        crate::api::publish::broadcast_all_updates(&ctx.publisher, &row).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bybit_public_trade_and_ticker() {
        let trades = parse_bybit(
            Instrument::Bitcoin,
            &json!({"topic":"publicTrade.BTCUSDT","data":[{"s":"BTCUSDT","p":"100","v":"0.5","S":"Sell","T":1234}]}),
            MarketKind::Spot,
        );
        assert_eq!(trades.trades.len(), 1);
        assert!(!trades.trades[0].is_buy);
        let ticker = parse_bybit(
            Instrument::Bitcoin,
            &json!({"topic":"tickers.BTCUSDT","ts":1234,"data":{"symbol":"BTCUSDT","lastPrice":"101","openInterest":"12.5"}}),
            MarketKind::Perpetual,
        );
        assert_eq!(ticker.open_interest[0].1, 12.5);
        assert_eq!(ticker.perpetual_prices[0].1, 101.0);
    }

    #[test]
    fn normalizes_okx_contract_sizes_to_btc() {
        let okx = parse_okx(
            Instrument::Bitcoin,
            &json!({
                "arg":{"channel":"trades","instId":"BTC-USDT-SWAP"},
                "data":[{"instId":"BTC-USDT-SWAP","px":"100","sz":"5","side":"buy","ts":"1234"}]
            }),
            0.01,
        );
        assert_eq!(okx.trades[0].quantity_base, 0.05);
    }

    #[test]
    fn selected_adapters_reject_other_symbols_and_preserve_spot_perp_units() {
        let bybit = json!({"topic":"publicTrade.BTCUSDT","data":[
            {"s":"BTCUSDT","p":"100","v":"2","S":"Buy","T":1234},
            {"s":"ETHUSDT","p":"100","v":"999","S":"Buy","T":1234}
        ]});
        for market in [MarketKind::Spot, MarketKind::Perpetual] {
            let updates = parse_bybit(Instrument::Bitcoin, &bybit, market);
            assert_eq!(updates.trades.len(), 1);
            assert_eq!(updates.trades[0].market, market);
            assert_eq!(updates.trades[0].quantity_base, 2.0);
        }
        assert!(parse_bybit(Instrument::Bitcoin,
            &json!({"topic":"tickers.ETHUSDT","ts":1234,"data":{"symbol":"ETHUSDT","openInterest":"100"}}),
            MarketKind::Perpetual
        ).open_interest.is_empty());
        let spot = parse_okx(
            Instrument::Bitcoin,
            &json!({"arg":{"channel":"trades","instId":"BTC-USDT"},
            "data":[{"instId":"BTC-USDT","px":"100","sz":"2","side":"buy","ts":"1234"}]}),
            0.01,
        );
        assert_eq!(spot.trades[0].quantity_base, 2.0);
        assert_eq!(spot.trades[0].market, MarketKind::Spot);
        assert!(parse_okx(
            Instrument::Bitcoin,
            &json!({"arg":{"channel":"trades","instId":"ETH-USDT-SWAP"},
            "data":[{"instId":"ETH-USDT-SWAP","px":"100","sz":"2","side":"buy","ts":"1234"}]}),
            0.01
        )
        .trades
        .is_empty());
        let hl = parse_hyperliquid(
            Instrument::Bitcoin,
            &json!({"channel":"trades","data":[
                {"coin":"BTC","px":"100","sz":"2","side":"B","time":1234},
                {"coin":"@142","px":"100","sz":"3","side":"A","time":1234},
                {"coin":"HYPE","px":"100","sz":"999","side":"B","time":1234}
            ]}),
            "@142",
        );
        assert_eq!(hl.trades.len(), 2);
        assert_eq!(hl.trades[0].market, MarketKind::Perpetual);
        assert_eq!(hl.trades[1].market, MarketKind::Spot);
        assert!(!hl.trades[1].is_buy);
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
            hyperliquid_spot_coin(Instrument::Bitcoin, &metadata).as_deref(),
            Some("@142")
        );
    }

    #[test]
    fn venue_rate_policies_respect_documented_connection_and_heartbeat_limits() {
        let hyperliquid = Adapter::Hyperliquid.rate_policy();
        assert!(hyperliquid.min_reconnect_delay_ms >= 2_000);
        assert!(hyperliquid.heartbeat_secs < 60);
        assert!(hyperliquid.silence_timeout_secs <= 60);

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
