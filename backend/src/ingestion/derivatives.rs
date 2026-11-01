//! Public perpetual mark/index premium, legacy funding, and reported liquidations.
//! Premium uses fresh same-venue price pairs and base-asset OI weights. Legacy
//! funding remains normalized to eight hours for stored-data compatibility.
//! Liquidations are observed quote notionals, not estimates of omitted events.
use crate::domain::derivatives::{FundingObservation, LiquidatedSide, Liquidation};
use crate::domain::premium::{self, PremiumObservation};
use crate::domain::DerivativeMetrics;
use crate::domain::Instrument;
use crate::exchanges::http::check_response;
use crate::{
    api::protocol::WebSocketMessage,
    app::market::MarketContext,
    domain::time::current_unix_time,
    ingestion::aggregation::{Venue, VenueOpenInterestSnapshot},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tokio_tungstenite::{connect_async, tungstenite::Message};

const FUNDING_MAX_AGE_MS: u64 = 180_000;
const LIQUIDATION_RETENTION_MS: u64 = 180_000;
// Hyperliquid has no market-wide liquidation subscription on its public WebSocket API.
const LIQUIDATION_VENUES: [Venue; 3] = [Venue::Binance, Venue::Bybit, Venue::Okx];

#[derive(Default)]
struct Minute {
    metrics: DerivativeMetrics,
    seen: HashSet<(Venue, String)>,
    premium_average: premium::PremiumAverage,
}

#[derive(Default)]
struct DerivativesState {
    premium: [Option<PremiumObservation>; 4],
    funding: BTreeMap<Venue, FundingObservation>,
    connections: BTreeMap<Venue, u64>,
    minutes: BTreeMap<u64, Minute>,
    started_at: u64,
}

impl DerivativesState {
    fn sample_premium(&mut self, now: u64, open_interest: &[VenueOpenInterestSnapshot]) {
        let snapshot = premium::aggregate(now, &self.premium, open_interest);
        let entry = self.minutes.entry(now / 60_000 * 60_000).or_default();
        entry.premium_average.observe(now, snapshot);
        entry.premium_average.apply(&mut entry.metrics);
    }
    fn funding_snapshot(
        &self,
        now: u64,
        open_interest: &[VenueOpenInterestSnapshot],
    ) -> (Option<f64>, u8) {
        let mut weighted = 0.0;
        let mut weight = 0.0;
        let mut mask = 0;
        for oi in open_interest {
            let Some(observation) = self.funding.get(&oi.venue) else {
                continue;
            };
            if !oi.fresh
                || !oi.value_base.is_finite()
                || oi.value_base <= 0.0
                || observation.time > now
                || now - observation.time > FUNDING_MAX_AGE_MS
            {
                continue;
            }
            weighted += observation.rate_8h * oi.value_base;
            weight += oi.value_base;
            mask |= oi.venue.bit();
        }
        let rate = weighted / weight;
        if weight > 0.0 && weight.is_finite() && rate.is_finite() {
            (Some(rate), mask)
        } else {
            (None, 0)
        }
    }

    fn sample_funding(&mut self, now: u64, open_interest: &[VenueOpenInterestSnapshot]) {
        let (funding_rate, funding_venues) = self.funding_snapshot(now, open_interest);
        let entry = self.minutes.entry(now / 60_000 * 60_000).or_default();
        entry.metrics.funding_rate = funding_rate;
        entry.metrics.funding_venues = funding_venues;
    }

    fn sample(&mut self, now: u64) {
        if self.started_at == 0 {
            self.started_at = now;
        }
        let minute = now / 60_000 * 60_000;
        let active = self
            .connections
            .keys()
            .fold(0, |mask, venue| mask | venue.bit());
        let continuous = LIQUIDATION_VENUES.iter().all(|venue| {
            self.connections
                .get(venue)
                .is_some_and(|since| *since <= minute)
        });
        let entry = self.minutes.entry(minute).or_default();
        if active != 0 {
            entry.metrics.liquidations.get_or_insert(0.0);
            entry.metrics.long_liquidations.get_or_insert(0.0);
            entry.metrics.short_liquidations.get_or_insert(0.0);
        }
        entry.metrics.liquidation_venues |= active;
        entry.metrics.liquidation_partial |= !continuous || self.started_at > minute;
        self.minutes
            .retain(|time, _| time.saturating_add(60_000 + LIQUIDATION_RETENTION_MS) > now);
    }

    fn record(&mut self, venue: Venue, event: Liquidation, now: u64) -> bool {
        if !event.notional.is_finite()
            || event.notional <= 0.0
            || event.time == 0
            || (self.started_at > 0 && event.time < self.started_at)
            || event.time > now.saturating_add(5_000)
            || now.saturating_sub(event.time) > LIQUIDATION_RETENTION_MS
        {
            return false;
        }
        let minute = event.time / 60_000 * 60_000;
        let entry = self.minutes.entry(minute).or_insert_with(|| Minute {
            metrics: DerivativeMetrics {
                liquidation_partial: true,
                ..Default::default()
            },
            ..Default::default()
        });
        if entry.seen.len() >= 100_000 {
            entry.metrics.liquidation_partial = true;
            return false;
        }
        let total = entry.metrics.liquidations.unwrap_or(0.0) + event.notional;
        if !total.is_finite() || !entry.seen.insert((venue, event.key)) {
            return false;
        }
        entry.metrics.liquidations = Some(total);
        let longs = entry.metrics.long_liquidations.get_or_insert(0.0);
        let shorts = entry.metrics.short_liquidations.get_or_insert(0.0);
        match event.side {
            LiquidatedSide::Long => *longs += event.notional,
            LiquidatedSide::Short => *shorts += event.notional,
        }

        entry.metrics.liquidation_venues |= venue.bit();
        true
    }
}

pub async fn start(ctx: Arc<MarketContext>) {
    let state = Arc::new(Mutex::new(DerivativesState::default()));
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(%error, "could not create derivatives HTTP client");
            return;
        }
    };
    for venue in Venue::ALL {
        ctx.tasks.service(
            "premium poller",
            poll_premium(ctx.clone(), state.clone(), client.clone(), venue),
        );
        ctx.tasks.service(
            "funding poller",
            poll_funding(ctx.clone(), state.clone(), client.clone(), venue),
        );
    }
    for venue in LIQUIDATION_VENUES {
        ctx.tasks.service(
            "liquidation stream",
            liquidation_stream(ctx.clone(), state.clone(), client.clone(), venue),
        );
    }
    ctx.tasks
        .service("derivatives publisher", publish(ctx.clone(), state));
    crate::app::lifecycle::wait_for_shutdown(&mut ctx.shutdown_rx.clone()).await;
}

async fn publish(ctx: Arc<MarketContext>, state: Arc<Mutex<DerivativesState>>) {
    let mut shutdown = ctx.shutdown_rx.clone();
    let mut interval =
        tokio::time::interval(Duration::from_millis(ctx.aggregation.publish_interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut published = BTreeMap::new();
    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! { _ = shutdown.changed() => break, _ = interval.tick() => {} }
        let now = current_unix_time();
        let open_interest = ctx
            .market_aggregator
            .lock()
            .await
            .open_interest_snapshot(now);
        let snapshots = {
            let mut state = state.lock().await;
            state.sample(now);
            state.sample_funding(now, &open_interest);
            state.sample_premium(now, &open_interest);
            state
                .minutes
                .iter()
                .map(|(&time, minute)| (time, minute.metrics))
                .collect::<Vec<_>>()
        };
        for (time, metrics) in snapshots {
            if published.get(&time) == Some(&metrics) {
                continue;
            }
            ctx.buffer
                .lock()
                .await
                .update_derivatives(time / 1_000, metrics);
            let message = WebSocketMessage::DerivativesUpdate { time, metrics };
            if let Ok(json) = message.to_json() {
                let _ = ctx.live_tx.send(json);
            }
            published.insert(time, metrics);
        }
        published.retain(|time, _| time.saturating_add(60_000 + LIQUIDATION_RETENTION_MS) > now);
        let state = state.lock().await;
        for venue in Venue::ALL {
            let observation = state.premium[venue as usize];
            let fresh = observation.is_some_and(|p| p.fresh(now));
            ctx.health.update_component_with_metrics(
                format!("premium_{}", venue.as_str()),
                if fresh {
                    crate::health::HealthStatus::Healthy
                } else {
                    crate::health::HealthStatus::Degraded
                },
                (!fresh).then(|| "missing or stale mark/index pair".into()),
                Some(json!({"observation": observation})),
            );
            let age = state
                .funding
                .get(&venue)
                .map(|f| now.saturating_sub(f.time));
            let fresh = state
                .funding
                .get(&venue)
                .is_some_and(|f| f.time <= now && now - f.time <= FUNDING_MAX_AGE_MS);
            ctx.health.update_component_with_metrics(
                format!("funding_{}", venue.as_str()),
                if fresh {
                    crate::health::HealthStatus::Healthy
                } else {
                    crate::health::HealthStatus::Degraded
                },
                (!fresh).then(|| "missing or stale funding observation".into()),
                Some(json!({"age_ms": age})),
            );
        }
        for venue in LIQUIDATION_VENUES {
            let connected = state.connections.contains_key(&venue);
            ctx.health.update_component(
                format!("liquidations_{}", venue.as_str()),
                if connected {
                    crate::health::HealthStatus::Healthy
                } else {
                    crate::health::HealthStatus::Degraded
                },
                (!connected).then(|| "liquidation subscription unavailable".into()),
            );
        }
        let (rate, mask) = state.funding_snapshot(now, &open_interest);
        let premium = premium::aggregate(now, &state.premium, &open_interest);
        metrics::gauge!("aggregate_premium_venue_count", "symbol" => ctx.binance.symbol.clone())
            .set(premium.venues.count_ones() as f64);
        metrics::gauge!("aggregate_premium_index", "symbol" => ctx.binance.symbol.clone())
            .set(premium.value.unwrap_or(f64::NAN));
        metrics::gauge!("aggregate_funding_venue_count", "symbol" => ctx.binance.symbol.clone())
            .set(mask.count_ones() as f64);
        if let Some(rate) = rate {
            metrics::gauge!("aggregate_funding_rate_8h", "symbol" => ctx.binance.symbol.clone())
                .set(rate);
        }
        for venue in LIQUIDATION_VENUES {
            metrics::gauge!("liquidation_feed_connected", "symbol" => ctx.binance.symbol.clone(), "venue" => venue.as_str()).set(
                if state.connections.contains_key(&venue) {
                    1.0
                } else {
                    0.0
                },
            );
        }
    }
}

async fn poll_premium(
    ctx: Arc<MarketContext>,
    state: Arc<Mutex<DerivativesState>>,
    client: reqwest::Client,
    venue: Venue,
) {
    let mut shutdown = ctx.shutdown_rx.clone();
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! { _ = shutdown.changed() => break, _ = interval.tick() => {} }
        let result = tokio::select! {
            _ = shutdown.changed() => break,
            result = crate::exchanges::premium::fetch(&client, &ctx, venue) => result,
        };
        match result {
            Ok(observation) => {
                let mut state = state.lock().await;
                let slot = &mut state.premium[venue as usize];
                if slot.is_none_or(|old| {
                    observation.mark_time >= old.mark_time
                        && observation.index_time >= old.index_time
                }) {
                    *slot = Some(observation);
                }
            }
            Err(error) => {
                tracing::warn!(event = "premium.poll_failed", symbol = %ctx.binance.symbol, venue = venue.as_str(), market = "perpetual", %error, "premium poll failed; stale price pairs will expire")
            }
        }
    }
}

async fn poll_funding(
    ctx: Arc<MarketContext>,
    state: Arc<Mutex<DerivativesState>>,
    client: reqwest::Client,
    venue: Venue,
) {
    let mut shutdown = ctx.shutdown_rx.clone();
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! { _ = shutdown.changed() => break, _ = interval.tick() => {} }
        let result = tokio::select! {
            _ = shutdown.changed() => break,
            result = fetch_funding(&client, &ctx, venue) => result,
        };
        match result {
            Ok(observation) => {
                state.lock().await.funding.insert(venue, observation);
            }
            Err(error) => {
                tracing::warn!(event = "funding.poll_failed", symbol = %ctx.binance.symbol, venue = venue.as_str(), market = "perpetual", %error, "funding poll failed; stale observations will expire")
            }
        }
    }
}

async fn liquidation_stream(
    ctx: Arc<MarketContext>,
    state: Arc<Mutex<DerivativesState>>,
    client: reqwest::Client,
    venue: Venue,
) {
    let mut shutdown = ctx.shutdown_rx.clone();
    let mut delay = 1;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let started = Instant::now();
        let result = tokio::select! {
            _ = shutdown.changed() => break,
            result = liquidation_connection(&ctx, &state, &client, venue) => result,
        };
        {
            let mut state = state.lock().await;
            state.connections.remove(&venue);
            state.sample(current_unix_time());
        }
        if started.elapsed() > Duration::from_secs(300) {
            delay = 1;
        }
        if let Err(error) = result {
            tracing::warn!(event = "feed.disconnected", symbol = %ctx.binance.symbol, venue = venue.as_str(), market = "perpetual", feed = "liquidations", retry_ms = delay * 1000, %error, "market-data stream disconnected");
        }
        tokio::select! { _ = shutdown.changed() => break, _ = tokio::time::sleep(Duration::from_secs(delay)) => {} }
        delay = (delay * 2).min(60);
    }
    state.lock().await.connections.remove(&venue);
}

async fn liquidation_connection(
    ctx: &MarketContext,
    state: &Mutex<DerivativesState>,
    client: &reqwest::Client,
    venue: Venue,
) -> Result<(), String> {
    let contract_base = if venue == Venue::Okx {
        Some(crate::exchanges::okx::contract_size(ctx.binance.instrument(), client).await?)
    } else {
        None
    };
    let (url, subscription) = match venue {
        Venue::Binance => (
            "wss://fstream.binance.com/market/ws",
            json!({"method":"SUBSCRIBE","params":[format!("{}@forceOrder", ctx.binance.symbol.to_ascii_lowercase())],"id":1}),
        ),
        Venue::Bybit => (
            ctx.aggregation.bybit_perp_ws_url.as_str(),
            json!({"op":"subscribe","args":[format!("allLiquidation.{}", ctx.binance.symbol)]}),
        ),
        Venue::Okx => (
            ctx.aggregation.okx_ws_url.as_str(),
            json!({"op":"subscribe","args":[{"channel":"liquidation-orders","instType":"SWAP"}]}),
        ),
        _ => return Err("unsupported liquidation venue".into()),
    };
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(15), connect_async(url))
        .await
        .map_err(|_| "liquidation connection timeout")?
        .map_err(|e| e.to_string())?;
    socket
        .send(Message::Text(subscription.to_string().into()))
        .await
        .map_err(|e| e.to_string())?;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut last_received = Instant::now();
    let mut subscribed = false;
    let subscription_started = Instant::now();
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if last_received.elapsed() > Duration::from_secs(60) || (!subscribed && subscription_started.elapsed() > Duration::from_secs(20)) { return Err("liquidation heartbeat/subscription timeout".into()); }
                let message = match venue {
                    Venue::Binance => Message::Ping(Vec::new().into()),
                    Venue::Bybit => Message::Text(json!({"op":"ping"}).to_string().into()),
                    _ => Message::Text("ping".into()),
                };
                socket.send(message).await.map_err(|e| e.to_string())?;
            }
            message = socket.next() => {
                let message = message.ok_or("liquidation stream closed")?.map_err(|e| e.to_string())?;
                last_received = Instant::now();
                match message {
                    Message::Ping(data) => socket.send(Message::Pong(data)).await.map_err(|e| e.to_string())?,
                    Message::Close(_) => return Err("liquidation stream closed".into()),
                    Message::Text(text) if text.as_str() != "pong" => {
                        let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                        check_liquidation_message(venue, &value)?;
                        let acknowledged = match venue {
                            Venue::Binance => value.get("id").and_then(Value::as_u64) == Some(1) && value.get("result") == Some(&Value::Null),
                            Venue::Bybit => value.get("op").and_then(Value::as_str) == Some("subscribe") && value.get("success") == Some(&Value::Bool(true)),
                            _ => value.get("event").and_then(Value::as_str) == Some("subscribe"),
                        };
                        let now = current_unix_time();
                        let mut state = state.lock().await;
                        if acknowledged && !subscribed {
                            subscribed = true;
                            state.connections.insert(venue, now);
                            tracing::info!(event = "feed.subscribed", symbol = %ctx.binance.symbol, venue = venue.as_str(), market = "perpetual", feed = "liquidations", "market-data subscription acknowledged");
                        }
                        state.sample(now);
                        for event in parse_liquidations(ctx.binance.instrument(), venue, &value, contract_base) {
                            let accepted = state.record(venue, event, now);
                            metrics::counter!("liquidation_events_total", "symbol" => ctx.binance.symbol.clone(), "venue" => venue.as_str(), "status" => if accepted { "accepted" } else { "ignored" }).increment(1);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn check_liquidation_message(venue: Venue, value: &Value) -> Result<(), String> {
    // OKX notices carry nonzero codes but do not reject the subscription or close
    // the socket. Keep REST response validation strict and handle notices here.
    if venue == Venue::Okx && value.get("event").and_then(Value::as_str) == Some("notice") {
        tracing::info!(venue = venue.as_str(), notice = %value, "liquidation feed notice");
        return Ok(());
    }
    check_response(value)?;
    if value.get("event").and_then(Value::as_str) == Some("error") {
        return Err(value.to_string());
    }
    Ok(())
}

#[cfg(test)]
fn parse_funding(venue: Venue, rate: &Value, info: &Value, now: u64) -> Option<FundingObservation> {
    match venue {
        Venue::Binance => crate::exchanges::binance::derivatives::parse_funding(
            Instrument::Bitcoin,
            rate,
            info,
            now,
        ),
        Venue::Bybit => {
            crate::exchanges::bybit::parse_funding(Instrument::Bitcoin, rate, info, now)
        }
        Venue::Okx => crate::exchanges::okx::parse_funding(Instrument::Bitcoin, rate, info, now),
        Venue::Hyperliquid => {
            crate::exchanges::hyperliquid::parse_funding(Instrument::Bitcoin, rate, info, now)
        }
    }
}
fn parse_liquidations(
    instrument: Instrument,
    venue: Venue,
    value: &Value,
    unit: Option<f64>,
) -> Vec<Liquidation> {
    match venue {
        Venue::Binance => {
            crate::exchanges::binance::derivatives::parse_liquidations(instrument, value, unit)
        }
        Venue::Bybit => crate::exchanges::bybit::parse_liquidations(instrument, value, unit),
        Venue::Okx => crate::exchanges::okx::parse_liquidations(instrument, value, unit),
        Venue::Hyperliquid => Vec::new(),
    }
}

async fn fetch_funding(
    client: &reqwest::Client,
    ctx: &MarketContext,
    venue: Venue,
) -> Result<FundingObservation, String> {
    match venue {
        Venue::Binance => {
            crate::exchanges::binance::derivatives::fetch_funding(
                ctx.binance.instrument(),
                client,
                &ctx.binance.api_base_url,
            )
            .await
        }
        Venue::Bybit => {
            crate::exchanges::bybit::fetch_funding(ctx.binance.instrument(), client).await
        }
        Venue::Okx => crate::exchanges::okx::fetch_funding(ctx.binance.instrument(), client).await,
        Venue::Hyperliquid => {
            crate::exchanges::hyperliquid::fetch_funding(
                ctx.binance.instrument(),
                client,
                &ctx.aggregation.hyperliquid_api_url,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn okx_notices_do_not_disconnect_liquidations_or_relax_rest_validation() {
        for (code, message) in [
            (
                "64010",
                "WebSocket port 8443 will be retired soon. Please migrate to port 443.",
            ),
            (
                "64008",
                "The connection will soon be closed for a service upgrade. Please reconnect.",
            ),
        ] {
            let notice = json!({"event":"notice","code":code,"msg":message});
            assert!(check_liquidation_message(Venue::Okx, &notice).is_ok());
            assert!(check_response(&notice).is_err());
            assert!(
                parse_liquidations(Instrument::Bitcoin, Venue::Okx, &notice, Some(0.01)).is_empty()
            );
        }
        assert!(check_liquidation_message(
            Venue::Okx,
            &json!({"event":"subscribe","arg":{"channel":"liquidation-orders","instType":"SWAP"}}),
        )
        .is_ok());
    }

    #[test]
    fn liquidation_subscription_failures_still_force_a_reconnect() {
        for (venue, value) in [
            (
                Venue::Okx,
                json!({"event":"error","code":"60012","msg":"invalid request"}),
            ),
            (
                Venue::Okx,
                json!({"event":"error","msg":"subscription failed"}),
            ),
            (Venue::Okx, json!({"code":"60012","msg":"invalid request"})),
            (Venue::Binance, json!({"code":2,"msg":"invalid request"})),
            (
                Venue::Bybit,
                json!({"op":"subscribe","success":false,"ret_msg":"topic not found"}),
            ),
        ] {
            assert!(check_liquidation_message(venue, &value).is_err());
        }
    }

    fn oi(venue: Venue, value_base: f64, fresh: bool) -> VenueOpenInterestSnapshot {
        VenueOpenInterestSnapshot {
            venue,
            value_base,
            fresh,
            age_ms: Some(0),
        }
    }

    #[test]
    fn premium_expiry_and_coverage_changes_do_not_rewrite_completed_minutes() {
        let mut state = DerivativesState::default();
        state.premium[0] = PremiumObservation::new(99.0, 100.0, 120_000, 120_000);
        state.premium[1] = PremiumObservation::new(101.0, 100.0, 120_000, 120_000);
        let weights = [oi(Venue::Binance, 10.0, true), oi(Venue::Bybit, 20.0, true)];
        state.sample_premium(120_001, &weights);
        assert_eq!(state.minutes[&120_000].metrics.premium_index, Some(0.0));
        assert!(!state.minutes[&120_000].metrics.premium_coverage_changed);
        state.sample_premium(121_000, &weights[..1]);
        assert!(state.minutes[&120_000].metrics.premium_coverage_changed);
        let closed = state.minutes[&120_000].metrics;
        state.sample_premium(180_001, &weights);
        assert_eq!(state.minutes[&120_000].metrics, closed);
        assert_eq!(state.minutes[&180_000].metrics.premium_index, None);
        assert_eq!(state.minutes[&180_000].metrics.premium_venues, 0);
        assert_eq!(
            state.minutes[&180_000].metrics.premium_components,
            [None; 4]
        );
    }

    #[test]
    fn funding_uses_each_candles_oi_and_never_reweights_closed_minutes() {
        let mut state = DerivativesState::default();
        state.funding.insert(
            Venue::Binance,
            FundingObservation::new(0.0001, 8.0, 120_000).unwrap(),
        );
        state.funding.insert(
            Venue::Hyperliquid,
            FundingObservation::new(-0.000025, 1.0, 120_000).unwrap(),
        );
        let first = [
            oi(Venue::Binance, 10.0, true),
            oi(Venue::Hyperliquid, 30.0, true),
        ];
        state.sample_funding(120_001, &first);
        assert!((state.minutes[&120_000].metrics.funding_rate.unwrap() + 0.000125).abs() < 1e-12);
        let second = [
            oi(Venue::Binance, 30.0, true),
            oi(Venue::Hyperliquid, 10.0, true),
        ];
        state.sample_funding(180_001, &second);
        assert!((state.minutes[&180_000].metrics.funding_rate.unwrap() - 0.000025).abs() < 1e-12);
        assert!((state.minutes[&120_000].metrics.funding_rate.unwrap() + 0.000125).abs() < 1e-12);
        // Liquidation updates must not replace the candle's recorded funding estimate.
        state.sample(180_002);
        assert!(state.minutes[&180_000].metrics.funding_rate.is_some());
        assert_eq!(
            state.funding_snapshot(120_000 + FUNDING_MAX_AGE_MS + 1, &first),
            (None, 0)
        );
        assert_eq!(state.funding_snapshot(119_999, &first), (None, 0));
        assert_eq!(
            state.funding_snapshot(120_001, &[oi(Venue::Binance, 10.0, false)]),
            (None, 0)
        );
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                state.funding_snapshot(120_001, &[oi(Venue::Binance, value, true)]),
                (None, 0)
            );
        }
        state.funding.insert(
            Venue::Bybit,
            FundingObservation::new(0.0, 4.0, 120_000).unwrap(),
        );
        assert_eq!(
            state.funding_snapshot(120_001, &[oi(Venue::Bybit, 5.0, true)]),
            (Some(0.0), Venue::Bybit.bit())
        );
        for (rate, hours) in [(f64::NAN, 8.0), (0.1, 0.0), (f64::MAX, 0.01)] {
            assert!(FundingObservation::new(rate, hours, 1_000).is_none());
        }
    }

    #[test]
    fn funding_adapters_do_not_require_trading_volume() {
        let cases = [
            (
                Venue::Binance,
                json!({"symbol":"BTCUSDT","lastFundingRate":"0.0001"}),
                json!([{"symbol":"BTCUSDT","fundingIntervalHours":4}]),
                0.0002,
            ),
            (
                Venue::Bybit,
                json!({"result":{"list":[{"symbol":"BTCUSDT","fundingRate":"-0.0001","fundingIntervalHour":"8"}]}}),
                Value::Null,
                -0.0001,
            ),
            (
                Venue::Okx,
                json!({"data":[{"instId":"BTC-USDT-SWAP","fundingRate":"0.0002","fundingTime":"1000","nextFundingTime":"28801000"}]}),
                Value::Null,
                0.0002,
            ),
            (
                Venue::Hyperliquid,
                json!([{"universe":[{"name":"ETH"},{"name":"BTC"}]},[{"funding":"1"},{"funding":"0.0000125"}]]),
                Value::Null,
                0.0001,
            ),
        ];
        for (venue, rate, info, expected) in cases {
            let observation = parse_funding(venue, &rate, &info, 1_000).unwrap();
            assert!((observation.rate_8h - expected).abs() < 1e-12, "{venue:?}");
            assert!(parse_funding(venue, &Value::Null, &info, 1_000).is_none());
        }
    }

    #[test]
    fn binance_default_interval_requires_successful_metadata_and_valid_symbol() {
        let rate = json!({"symbol":"BTCUSDT","lastFundingRate":"0.0001"});
        assert_eq!(
            parse_funding(Venue::Binance, &rate, &json!([]), 1)
                .unwrap()
                .rate_8h,
            0.0001
        );
        assert!(parse_funding(Venue::Binance, &rate, &Value::Null, 1).is_none());
        assert!(parse_funding(
            Venue::Binance,
            &json!({"symbol":"ETHUSDT","lastFundingRate":"0.0001"}),
            &json!([]),
            1
        )
        .is_none());
    }

    fn event(time: u64, amount: f64, key: &str) -> Liquidation {
        Liquidation {
            time,
            notional: amount,
            side: LiquidatedSide::Long,
            key: key.into(),
        }
    }

    #[test]
    fn liquidation_totals_follow_event_candles_and_deduplicate_replays() {
        let now = 180_000;
        let mut state = DerivativesState::default();
        state.sample(120_000);
        state.sample(now);
        assert!(state.record(Venue::Bybit, event(179_900, 100.0, "first"), now));
        assert!(!state.record(Venue::Bybit, event(179_900, 100.0, "first"), now));
        assert!(state.record(Venue::Okx, event(179_900, 200.0, "first"), now));
        assert!(state.record(Venue::Bybit, event(180_000, 400.0, "next"), now));
        assert_eq!(state.minutes[&120_000].metrics.liquidations, Some(300.0));
        assert_eq!(state.minutes[&180_000].metrics.liquidations, Some(400.0));
        assert!(!state.record(Venue::Bybit, event(1, 1.0, "old"), now + 1_000));
        assert!(!state.record(Venue::Bybit, event(now + 10_000, 1.0, "future"), now));
        assert!(!state.record(Venue::Bybit, event(now, f64::NAN, "invalid"), now));
        state.sample(now + LIQUIDATION_RETENTION_MS + 60_000);
        assert!(!state.minutes.contains_key(&120_000));
    }

    #[test]
    fn maps_exchange_sides_to_positions_and_preserves_both_sides_in_one_minute() {
        let mut state = DerivativesState::default();
        state.sample(120_000);
        let cases = [
            (
                Venue::Binance,
                json!({"e":"forceOrder","o":{"s":"BTCUSDT","S":"SELL","T":120001,"ap":"100","z":"2"}}),
                LiquidatedSide::Long,
            ),
            (
                Venue::Binance,
                json!({"e":"forceOrder","o":{"s":"BTCUSDT","S":"BUY","T":120002,"ap":"100","z":"3"}}),
                LiquidatedSide::Short,
            ),
            (
                Venue::Bybit,
                json!({"topic":"allLiquidation.BTCUSDT","data":[{"s":"BTCUSDT","S":"Buy","T":120001,"p":"100","v":"2"}]}),
                LiquidatedSide::Long,
            ),
            (
                Venue::Bybit,
                json!({"topic":"allLiquidation.BTCUSDT","data":[{"s":"BTCUSDT","S":"Sell","T":120002,"p":"100","v":"3"}]}),
                LiquidatedSide::Short,
            ),
        ];
        for (venue, message, expected) in cases {
            let events = parse_liquidations(Instrument::Bitcoin, venue, &message, None);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].side, expected);
            assert!(state.record(venue, events.into_iter().next().unwrap(), 180_000));
            let replay = parse_liquidations(Instrument::Bitcoin, venue, &message, None).remove(0);
            assert!(!state.record(venue, replay, 180_000));
        }
        let minute = state.minutes[&120_000].metrics;
        assert_eq!(minute.long_liquidations, Some(400.0));
        assert_eq!(minute.short_liquidations, Some(600.0));
        assert_eq!(minute.liquidations, Some(1_000.0));
        for (position, order, expected) in [
            ("long", "sell", Some(LiquidatedSide::Long)),
            ("short", "buy", Some(LiquidatedSide::Short)),
            ("net", "sell", Some(LiquidatedSide::Long)),
            ("net", "buy", Some(LiquidatedSide::Short)),
            ("net", "unknown", None),
            ("unknown", "buy", None),
        ] {
            let message = json!({"arg":{"channel":"liquidation-orders"},"data":[{"instId":"BTC-USDT-SWAP","details":[{"posSide":position,"side":order,"ts":"120001","bkPx":"100","sz":"200"}]}]});
            let events = parse_liquidations(Instrument::Bitcoin, Venue::Okx, &message, Some(0.01));
            assert_eq!(events.first().map(|event| event.side), expected);
        }
        for venue in [Venue::Binance, Venue::Bybit] {
            let message = if venue == Venue::Binance {
                json!({"e":"forceOrder","o":{"s":"BTCUSDT","T":120001,"ap":"100","z":"2"}})
            } else {
                json!({"topic":"allLiquidation.BTCUSDT","data":[{"s":"BTCUSDT","S":"unknown","T":120001,"p":"100","v":"2"}]})
            };
            assert!(parse_liquidations(Instrument::Bitcoin, venue, &message, None).is_empty());
        }
    }

    #[test]
    fn liquidation_coverage_distinguishes_unavailable_zero_and_partial() {
        let mut state = DerivativesState::default();
        state.sample(120_001);
        assert_eq!(state.minutes[&120_000].metrics.liquidations, None);
        assert_eq!(state.minutes[&120_000].metrics.long_liquidations, None);
        assert_eq!(state.minutes[&120_000].metrics.short_liquidations, None);
        for venue in LIQUIDATION_VENUES {
            state.connections.insert(venue, 120_002);
        }
        state.sample(120_003);
        assert_eq!(state.minutes[&120_000].metrics.liquidations, Some(0.0));
        assert_eq!(state.minutes[&120_000].metrics.long_liquidations, Some(0.0));
        assert_eq!(
            state.minutes[&120_000].metrics.short_liquidations,
            Some(0.0)
        );
        assert!(state.minutes[&120_000].metrics.liquidation_partial);
        state.sample(180_000);
        assert!(!state.minutes[&180_000].metrics.liquidation_partial);
        state.connections.remove(&Venue::Okx);
        state.sample(180_001);
        assert!(state.minutes[&180_000].metrics.liquidation_partial);
        state.connections.insert(Venue::Okx, 180_002);
        state.sample(180_003);
        assert!(state.minutes[&180_000].metrics.liquidation_partial);
    }

    #[test]
    fn coin_margined_liquidations_are_excluded() {
        for instrument in ["BTCUSD_PERP", "BTCUSD_260925"] {
            let message = json!({"e":"forceOrder","o":{"s":instrument,"S":"SELL","T":120000,"ap":"100","z":"2"}});
            assert!(
                parse_liquidations(Instrument::Bitcoin, Venue::Binance, &message, None).is_empty()
            );
        }
        for topic in ["allLiquidation.BTCUSD", "allLiquidation.BTCUSDT"] {
            let message = json!({"topic":topic,"data":[{"s":"BTCUSD","S":"Buy","T":120000,"p":"100","v":"3"}]});
            assert!(
                parse_liquidations(Instrument::Bitcoin, Venue::Bybit, &message, None).is_empty()
            );
        }
        let message = json!({"arg":{"channel":"liquidation-orders"},"data":[
            {"instId":"BTC-USD-SWAP","details":[{"posSide":"long","ts":"120000","bkPx":"100","sz":"999"}]},
            {"instId":"BTC-USDT-SWAP","details":[{"posSide":"short","ts":"120000","bkPx":"100","sz":"200"}]}
        ]});
        let events = parse_liquidations(Instrument::Bitcoin, Venue::Okx, &message, Some(0.01));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].notional, 200.0);
        assert_eq!(events[0].side, LiquidatedSide::Short);
    }

    #[test]
    fn liquidation_adapters_convert_units_and_reject_other_symbols() {
        let binance = json!({"e":"forceOrder","o":{"s":"BTCUSDT","S":"SELL","T":120000,"ap":"100","q":"999","z":"2"}});
        assert_eq!(
            parse_liquidations(Instrument::Bitcoin, Venue::Binance, &binance, None)[0].notional,
            200.0
        );
        let bybit = json!({"topic":"allLiquidation.BTCUSDT","data":[{"s":"BTCUSDT","S":"Buy","T":120000,"p":"100","v":"3"},{"s":"ETHUSDT","T":120000,"p":"100","v":"999"}]});
        let events = parse_liquidations(Instrument::Bitcoin, Venue::Bybit, &bybit, None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].notional, 300.0);
        let okx = json!({"arg":{"channel":"liquidation-orders"},"data":[{"instId":"BTC-USDT-SWAP","details":[{"posSide":"long","side":"sell","ts":"120000","bkPx":"100","sz":"200"}]},{"instId":"ETH-USDT-SWAP","details":[{"posSide":"long","side":"sell","ts":"120000","bkPx":"100","sz":"999"}]}]});
        let events = parse_liquidations(Instrument::Bitcoin, Venue::Okx, &okx, Some(0.01));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].notional, 200.0);
        assert!(parse_liquidations(Instrument::Bitcoin, Venue::Okx, &okx, None).is_empty());
    }
}
