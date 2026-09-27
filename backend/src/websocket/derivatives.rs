//! Public BTC perpetual funding and reported liquidation collection.
//! Funding uses 24h BTC base volume, normalized to an eight-hour rate. Liquidations
//! are observed quote notionals, not an estimate of events omitted by public feeds.
use super::{
    binance::BinanceContext, connection_manager::current_unix_time, market_aggregate::Venue,
    outbound::WebSocketMessage,
};
use crate::math::types::DerivativeMetrics;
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

#[derive(Debug, Clone, Copy)]
struct FundingObservation {
    rate_8h: f64,
    volume_btc: f64,
    time: u64,
}

impl FundingObservation {
    fn new(rate: f64, hours: f64, volume_btc: f64, time: u64) -> Option<Self> {
        if !rate.is_finite()
            || !hours.is_finite()
            || hours <= 0.0
            || hours > 24.0
            || !volume_btc.is_finite()
            || volume_btc <= 0.0
            || time == 0
        {
            return None;
        }
        let rate_8h = rate * 8.0 / hours;
        (rate_8h.is_finite() && (rate_8h * volume_btc).is_finite()).then_some(Self {
            rate_8h,
            volume_btc,
            time,
        })
    }
}

#[derive(Debug)]
struct Liquidation {
    time: u64,
    notional: f64,
    key: String,
}

#[derive(Default)]
struct Minute {
    metrics: DerivativeMetrics,
    seen: HashSet<(Venue, String)>,
}

#[derive(Default)]
struct DerivativesState {
    funding: BTreeMap<Venue, FundingObservation>,
    connections: BTreeMap<Venue, u64>,
    minutes: BTreeMap<u64, Minute>,
    started_at: u64,
}

impl DerivativesState {
    fn funding_snapshot(&self, now: u64) -> (Option<f64>, u8) {
        let mut weighted = 0.0;
        let mut volume = 0.0;
        let mut mask = 0;
        for (&venue, observation) in &self.funding {
            if observation.time > now || now - observation.time > FUNDING_MAX_AGE_MS {
                continue;
            }
            weighted += observation.rate_8h * observation.volume_btc;
            volume += observation.volume_btc;
            mask |= venue.bit();
        }
        let rate = weighted / volume;
        ((volume > 0.0 && rate.is_finite()).then_some(rate), mask)
    }

    fn sample(&mut self, now: u64) {
        if self.started_at == 0 {
            self.started_at = now;
        }
        let minute = now / 60_000 * 60_000;
        let (funding_rate, funding_venues) = self.funding_snapshot(now);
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
        entry.metrics.funding_rate = funding_rate;
        entry.metrics.funding_venues = funding_venues;
        if active != 0 {
            entry.metrics.liquidations.get_or_insert(0.0);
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
        entry.metrics.liquidation_venues |= venue.bit();
        true
    }
}

pub async fn start(ctx: Arc<BinanceContext>) {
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
    let mut tasks = tokio::task::JoinSet::new();
    for venue in Venue::ALL {
        tasks.spawn(poll_funding(
            ctx.clone(),
            state.clone(),
            client.clone(),
            venue,
        ));
    }
    for venue in LIQUIDATION_VENUES {
        tasks.spawn(liquidation_stream(
            ctx.clone(),
            state.clone(),
            client.clone(),
            venue,
        ));
    }
    tasks.spawn(publish(ctx, state));
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            tracing::warn!(%error, "derivatives task ended unexpectedly");
        }
    }
}

async fn publish(ctx: Arc<BinanceContext>, state: Arc<Mutex<DerivativesState>>) {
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
        let snapshots = {
            let mut state = state.lock().await;
            state.sample(now);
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
        let (rate, mask) = state.funding_snapshot(now);
        metrics::gauge!("aggregate_funding_venue_count").set(mask.count_ones() as f64);
        if let Some(rate) = rate {
            metrics::gauge!("aggregate_funding_rate_8h").set(rate);
        }
        for venue in LIQUIDATION_VENUES {
            metrics::gauge!("liquidation_feed_connected", "venue" => venue.as_str()).set(
                if state.connections.contains_key(&venue) {
                    1.0
                } else {
                    0.0
                },
            );
        }
    }
}

async fn poll_funding(
    ctx: Arc<BinanceContext>,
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
                tracing::warn!(venue = venue.as_str(), %error, "funding poll failed; stale observations will expire")
            }
        }
    }
}

async fn get(client: &reqwest::Client, url: impl AsRef<str>) -> Result<Value, String> {
    let value: Value = client
        .get(url.as_ref())
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    check_response(&value)?;
    Ok(value)
}

fn check_response(value: &Value) -> Result<(), String> {
    if value.get("success") == Some(&Value::Bool(false))
        || value
            .get("retCode")
            .is_some_and(|code| code.as_i64() != Some(0))
        || value.get("code").is_some_and(|code| {
            !matches!(code.as_str(), Some("0" | "00000")) && code.as_i64() != Some(0)
        })
    {
        return Err(format!("exchange rejected request: {value}"));
    }
    Ok(())
}

fn number(value: &Value, field: &str) -> Option<f64> {
    let value = value.get(field)?;
    let n = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
    n.is_finite().then_some(n)
}
fn timestamp(value: &Value, field: &str) -> Option<u64> {
    let value = value.get(field)?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}
fn first(value: &Value) -> Option<&Value> {
    value.get("data")?.as_array()?.first()
}
fn symbol(value: &Value, key: &str, expected: &str) -> bool {
    value.get(key).and_then(Value::as_str) == Some(expected)
}

async fn fetch_funding(
    client: &reqwest::Client,
    ctx: &BinanceContext,
    venue: Venue,
) -> Result<FundingObservation, String> {
    let now = current_unix_time();
    let observation = match venue {
        Venue::Binance => {
            let base = ctx.binance.api_base_url.trim_end_matches('/');
            let (rate, ticker, info) = tokio::try_join!(
                get(
                    client,
                    format!("{base}/fapi/v1/premiumIndex?symbol=BTCUSDT")
                ),
                get(client, format!("{base}/fapi/v1/ticker/24hr?symbol=BTCUSDT")),
                get(client, format!("{base}/fapi/v1/fundingInfo"))
            )?;
            parse_funding(venue, &rate, &ticker, &info, now)
        }
        Venue::Bybit => {
            let ticker = get(
                client,
                "https://api.bybit.com/v5/market/tickers?category=linear&symbol=BTCUSDT",
            )
            .await?;
            parse_funding(venue, &ticker, &Value::Null, &Value::Null, now)
        }
        Venue::Okx => {
            let (rate, ticker) = tokio::try_join!(
                get(
                    client,
                    "https://www.okx.com/api/v5/public/funding-rate?instId=BTC-USDT-SWAP"
                ),
                get(
                    client,
                    "https://www.okx.com/api/v5/market/ticker?instId=BTC-USDT-SWAP"
                )
            )?;
            parse_funding(venue, &rate, &ticker, &Value::Null, now)
        }
        Venue::Hyperliquid => {
            let data = client
                .post(&ctx.aggregation.hyperliquid_api_url)
                .json(&json!({"type":"metaAndAssetCtxs"}))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .error_for_status()
                .map_err(|e| e.to_string())?
                .json::<Value>()
                .await
                .map_err(|e| e.to_string())?;
            parse_funding(venue, &data, &Value::Null, &Value::Null, now)
        }
    };
    observation.ok_or_else(|| {
        "missing or invalid BTC funding rate, interval, or 24h base volume".to_string()
    })
}

fn parse_funding(
    venue: Venue,
    rate: &Value,
    ticker: &Value,
    info: &Value,
    now: u64,
) -> Option<FundingObservation> {
    let (rate, hours, volume) = match venue {
        Venue::Binance => {
            if !symbol(rate, "symbol", "BTCUSDT") || !symbol(ticker, "symbol", "BTCUSDT") {
                return None;
            }
            // fundingInfo contains only symbols whose default eight-hour interval was adjusted.
            let hours = match info
                .as_array()?
                .iter()
                .find(|item| symbol(item, "symbol", "BTCUSDT"))
            {
                Some(item) => number(item, "fundingIntervalHours")?,
                None => 8.0,
            };
            (
                number(rate, "lastFundingRate")?,
                hours,
                number(ticker, "volume")?,
            )
        }
        Venue::Bybit => {
            let item = rate.pointer("/result/list/0")?;
            if !symbol(item, "symbol", "BTCUSDT") {
                return None;
            }
            (
                number(item, "fundingRate")?,
                number(item, "fundingIntervalHour")?,
                number(item, "volume24h")?,
            )
        }
        Venue::Okx => {
            let rate = first(rate)?;
            let ticker = first(ticker)?;
            if !symbol(rate, "instId", "BTC-USDT-SWAP")
                || !symbol(ticker, "instId", "BTC-USDT-SWAP")
            {
                return None;
            }
            let hours = timestamp(rate, "nextFundingTime")?
                .checked_sub(timestamp(rate, "fundingTime")?)? as f64
                / 3_600_000.0;
            (
                number(rate, "fundingRate")?,
                hours,
                number(ticker, "volCcy24h")?,
            )
        }
        Venue::Hyperliquid => {
            let index = rate
                .get(0)?
                .get("universe")?
                .as_array()?
                .iter()
                .position(|item| symbol(item, "name", "BTC"))?;
            let item = rate.get(1)?.get(index)?;
            (number(item, "funding")?, 1.0, number(item, "dayBaseVlm")?)
        }
    };
    FundingObservation::new(rate, hours, volume, now)
}

fn parse_liquidations(venue: Venue, value: &Value, contract_btc: Option<f64>) -> Vec<Liquidation> {
    let mut events = Vec::new();
    let mut add = |item: &Value, time_key: &str, notional: Option<f64>| {
        if let (Some(time), Some(notional)) = (timestamp(item, time_key), notional) {
            events.push(Liquidation {
                time,
                notional,
                key: item.to_string(),
            });
        }
    };
    match venue {
        Venue::Binance => {
            let value = value.get("data").unwrap_or(value);
            if value.get("e").and_then(Value::as_str) == Some("forceOrder") {
                if let Some(order) = value.get("o").filter(|o| symbol(o, "s", "BTCUSDT")) {
                    // Executed cumulative quantity, not the original unfilled order quantity.
                    add(
                        order,
                        "T",
                        number(order, "ap")
                            .zip(number(order, "z"))
                            .map(|(p, q)| p * q),
                    );
                }
            }
        }
        Venue::Bybit
            if value.get("topic").and_then(Value::as_str) == Some("allLiquidation.BTCUSDT") =>
        {
            for item in value
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if symbol(item, "s", "BTCUSDT") {
                    add(
                        item,
                        "T",
                        number(item, "p").zip(number(item, "v")).map(|(p, q)| p * q),
                    );
                }
            }
        }
        Venue::Okx
            if value.pointer("/arg/channel").and_then(Value::as_str)
                == Some("liquidation-orders") =>
        {
            for item in value
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if !symbol(item, "instId", "BTC-USDT-SWAP") {
                    continue;
                }
                for detail in item
                    .get("details")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    add(
                        detail,
                        "ts",
                        number(detail, "bkPx")
                            .zip(number(detail, "sz"))
                            .zip(contract_btc)
                            .map(|((p, q), size)| p * q * size),
                    );
                }
            }
        }
        _ => {}
    }
    events
}

async fn liquidation_stream(
    ctx: Arc<BinanceContext>,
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
        if let Err(error) = result {
            tracing::warn!(venue = venue.as_str(), %error, "liquidation feed disconnected");
        }
        if started.elapsed() > Duration::from_secs(300) {
            delay = 1;
        }
        tokio::select! { _ = shutdown.changed() => break, _ = tokio::time::sleep(Duration::from_secs(delay)) => {} }
        delay = (delay * 2).min(60);
    }
    state.lock().await.connections.remove(&venue);
}

async fn liquidation_connection(
    ctx: &BinanceContext,
    state: &Mutex<DerivativesState>,
    client: &reqwest::Client,
    venue: Venue,
) -> Result<(), String> {
    let contract_btc = if venue == Venue::Okx {
        let value = get(
            client,
            "https://www.okx.com/api/v5/public/instruments?instType=SWAP&instId=BTC-USDT-SWAP",
        )
        .await?;
        let item = first(&value).ok_or("missing OKX contract metadata")?;
        if !symbol(item, "instId", "BTC-USDT-SWAP") || !symbol(item, "ctValCcy", "BTC") {
            return Err("unexpected OKX contract units".into());
        }
        let size = number(item, "ctVal")
            .filter(|size| *size > 0.0)
            .ok_or("invalid OKX contract size")?;
        let multiplier = number(item, "ctMult").unwrap_or(1.0);
        let size = size * multiplier;
        if !size.is_finite() || size <= 0.0 {
            return Err("invalid OKX contract multiplier".into());
        }
        Some(size)
    } else {
        None
    };
    let (url, subscription) = match venue {
        Venue::Binance => (
            "wss://fstream.binance.com/market/ws",
            json!({"method":"SUBSCRIBE","params":["btcusdt@forceOrder"],"id":1}),
        ),
        Venue::Bybit => (
            ctx.aggregation.bybit_perp_ws_url.as_str(),
            json!({"op":"subscribe","args":["allLiquidation.BTCUSDT"]}),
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
                        check_response(&value)?;
                        if value.get("event").and_then(Value::as_str) == Some("error") { return Err(value.to_string()); }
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
                            tracing::info!(venue = venue.as_str(), "liquidation feed subscribed");
                        }
                        state.sample(now);
                        for event in parse_liquidations(venue, &value, contract_btc) {
                            let accepted = state.record(venue, event, now);
                            metrics::counter!("liquidation_events_total", "venue" => venue.as_str(), "status" => if accepted { "accepted" } else { "ignored" }).increment(1);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn funding_is_volume_weighted_normalized_signed_and_expires() {
        let mut state = DerivativesState::default();
        state.funding.insert(
            Venue::Binance,
            FundingObservation::new(0.0001, 8.0, 10.0, 1_000).unwrap(),
        );
        state.funding.insert(
            Venue::Hyperliquid,
            FundingObservation::new(-0.000025, 1.0, 30.0, 1_000).unwrap(),
        );
        let (rate, mask) = state.funding_snapshot(1_001);
        assert!((rate.unwrap() - (-0.000125)).abs() < 1e-12);
        assert_eq!(mask, Venue::Binance.bit() | Venue::Hyperliquid.bit());
        assert_eq!(
            state.funding_snapshot(1_000 + FUNDING_MAX_AGE_MS + 1),
            (None, 0)
        );
        assert_eq!(state.funding_snapshot(999), (None, 0));
        state.funding.clear();
        state.funding.insert(
            Venue::Bybit,
            FundingObservation::new(0.0, 4.0, 1.0, 1_000).unwrap(),
        );
        assert_eq!(state.funding_snapshot(1_001).0, Some(0.0));
        for (rate, hours, volume) in [
            (f64::NAN, 8.0, 1.0),
            (0.1, 0.0, 1.0),
            (0.1, 8.0, -1.0),
            (0.1, 8.0, 0.0),
            (f64::MAX, 0.01, f64::MAX),
        ] {
            assert!(FundingObservation::new(rate, hours, volume, 1_000).is_none());
        }
    }

    #[test]
    fn funding_adapters_use_current_rates_and_btc_volume() {
        let cases = [
            (
                Venue::Binance,
                json!({"symbol":"BTCUSDT","lastFundingRate":"0.0001"}),
                json!({"symbol":"BTCUSDT","volume":"10","quoteVolume":"999999"}),
                json!([{"symbol":"BTCUSDT","fundingIntervalHours":4}]),
                0.0002,
                10.0,
            ),
            (
                Venue::Bybit,
                json!({"result":{"list":[{"symbol":"BTCUSDT","fundingRate":"-0.0001","fundingIntervalHour":"8","volume24h":"20"}]}}),
                Value::Null,
                Value::Null,
                -0.0001,
                20.0,
            ),
            (
                Venue::Okx,
                json!({"data":[{"instId":"BTC-USDT-SWAP","fundingRate":"0.0002","fundingTime":"1000","nextFundingTime":"28801000"}]}),
                json!({"data":[{"instId":"BTC-USDT-SWAP","volCcy24h":"30","vol24h":"3000"}]}),
                Value::Null,
                0.0002,
                30.0,
            ),
            (
                Venue::Hyperliquid,
                json!([{"universe":[{"name":"ETH"},{"name":"BTC"}]},[{"funding":"1","dayBaseVlm":"999999"},{"funding":"0.0000125","dayBaseVlm":"60"}]]),
                Value::Null,
                Value::Null,
                0.0001,
                60.0,
            ),
        ];
        for (venue, rate, ticker, info, expected_rate, expected_volume) in cases {
            let observation = parse_funding(venue, &rate, &ticker, &info, 1_000).unwrap();
            assert!(
                (observation.rate_8h - expected_rate).abs() < 1e-12,
                "{venue:?}"
            );
            assert_eq!(observation.volume_btc, expected_volume, "{venue:?}");
            assert!(parse_funding(venue, &Value::Null, &ticker, &info, 1_000).is_none());
        }
    }

    #[test]
    fn binance_default_interval_requires_successful_metadata_and_valid_symbol() {
        let rate = json!({"symbol":"BTCUSDT","lastFundingRate":"0.0001"});
        let ticker = json!({"symbol":"BTCUSDT","volume":"10"});
        assert_eq!(
            parse_funding(Venue::Binance, &rate, &ticker, &json!([]), 1)
                .unwrap()
                .rate_8h,
            0.0001
        );
        assert!(parse_funding(Venue::Binance, &rate, &ticker, &Value::Null, 1).is_none());
        assert!(parse_funding(
            Venue::Binance,
            &json!({"symbol":"ETHUSDT","lastFundingRate":"0.0001"}),
            &ticker,
            &json!([]),
            1
        )
        .is_none());
    }

    fn event(time: u64, amount: f64, key: &str) -> Liquidation {
        Liquidation {
            time,
            notional: amount,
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
    fn liquidation_coverage_distinguishes_unavailable_zero_and_partial() {
        let mut state = DerivativesState::default();
        state.sample(120_001);
        assert_eq!(state.minutes[&120_000].metrics.liquidations, None);
        for venue in LIQUIDATION_VENUES {
            state.connections.insert(venue, 120_002);
        }
        state.sample(120_003);
        assert_eq!(state.minutes[&120_000].metrics.liquidations, Some(0.0));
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
    fn liquidation_adapters_convert_units_and_reject_other_symbols() {
        let binance =
            json!({"e":"forceOrder","o":{"s":"BTCUSDT","T":120000,"ap":"100","q":"999","z":"2"}});
        assert_eq!(
            parse_liquidations(Venue::Binance, &binance, None)[0].notional,
            200.0
        );
        let bybit = json!({"topic":"allLiquidation.BTCUSDT","data":[{"s":"BTCUSDT","T":120000,"p":"100","v":"3"},{"s":"ETHUSDT","T":120000,"p":"100","v":"999"}]});
        let events = parse_liquidations(Venue::Bybit, &bybit, None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].notional, 300.0);
        let okx = json!({"arg":{"channel":"liquidation-orders"},"data":[{"instId":"BTC-USDT-SWAP","details":[{"ts":"120000","bkPx":"100","sz":"200"}]},{"instId":"ETH-USDT-SWAP","details":[{"ts":"120000","bkPx":"100","sz":"999"}]}]});
        let events = parse_liquidations(Venue::Okx, &okx, Some(0.01));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].notional, 200.0);
        assert!(parse_liquidations(Venue::Okx, &okx, None).is_empty());
    }
}
