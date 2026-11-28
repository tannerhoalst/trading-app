//! OI-weighted public funding estimates, normalized to eight hours.
use crate::domain::funding::FundingObservation;
use crate::domain::FundingMetrics;
#[cfg(test)]
use crate::domain::Instrument;
use crate::{
    api::protocol::WebSocketMessage,
    app::market::MarketContext,
    domain::time::current_unix_time,
    ingestion::aggregation::{Venue, VenueOpenInterestSnapshot},
};
use serde_json::json;
#[cfg(test)]
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::Mutex;

const FUNDING_MAX_AGE_MS: u64 = 180_000;
const MINUTE_RETENTION_MS: u64 = 180_000;

#[derive(Default)]
struct Minute {
    metrics: FundingMetrics,
}

#[derive(Default)]
struct DerivativesState {
    funding: BTreeMap<Venue, FundingObservation>,
    minutes: BTreeMap<u64, Minute>,
}

impl DerivativesState {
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
}

pub async fn start(ctx: Arc<MarketContext>) {
    let state = Arc::new(Mutex::new(DerivativesState::default()));
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(%error, "could not create funding HTTP client");
            return;
        }
    };
    for venue in Venue::ALL {
        ctx.session.tasks.service(
            "funding poller",
            poll_funding(ctx.clone(), state.clone(), client.clone(), venue),
        );
    }

    ctx.session
        .tasks
        .service("funding publisher", publish(ctx.clone(), state));
    crate::app::lifecycle::wait_for_shutdown(&mut ctx.session.shutdown_rx.clone()).await;
}

async fn publish(ctx: Arc<MarketContext>, state: Arc<Mutex<DerivativesState>>) {
    let mut shutdown = ctx.session.shutdown_rx.clone();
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
            .session
            .market_aggregator
            .lock()
            .await
            .open_interest_snapshot(now);
        let snapshots = {
            let mut state = state.lock().await;
            state
                .minutes
                .retain(|time, _| time.saturating_add(60_000 + MINUTE_RETENTION_MS) > now);
            state.sample_funding(now, &open_interest);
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
            let _publication = ctx.state.research.publication.lock().await;
            ctx.state
                .buffer
                .lock()
                .await
                .update_funding(time / 1_000, metrics);
            let rows = ctx
                .state
                .buffer
                .lock()
                .await
                .range(time / 1_000..time / 1_000 + 1);
            if crate::research::commit(&ctx, &rows, "live_funding")
                .await
                .is_none()
            {
                return;
            }
            let message = WebSocketMessage::FundingUpdate {
                time: crate::domain::time::UnixMillis(time),
                metrics,
            };
            if let Ok(json) = message.to_json() {
                let _ = ctx.publisher.live_tx.send(json);
            }
            published.insert(time, metrics);
        }
        published.retain(|time, _| time.saturating_add(60_000 + MINUTE_RETENTION_MS) > now);
        let state = state.lock().await;
        for venue in Venue::ALL {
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

        let (rate, mask) = state.funding_snapshot(now, &open_interest);
        metrics::gauge!("aggregate_funding_venue_count", "symbol" => ctx.binance.symbol.clone())
            .set(mask.count_ones() as f64);
        if let Some(rate) = rate {
            metrics::gauge!("aggregate_funding_rate_8h", "symbol" => ctx.binance.symbol.clone())
                .set(rate);
        }
    }
}

async fn poll_funding(
    ctx: Arc<MarketContext>,
    state: Arc<Mutex<DerivativesState>>,
    client: reqwest::Client,
    venue: Venue,
) {
    let mut shutdown = ctx.session.shutdown_rx.clone();
    // The Kraken ticker also provides the OI profile mark, which expires after 15 seconds.
    let mut interval = tokio::time::interval(Duration::from_secs(if venue == Venue::Kraken {
        10
    } else {
        60
    }));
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
                if !crate::research::record(
                    &ctx,
                    crate::storage::journal::Event::Funding {
                        venue,
                        rate_8h: observation.rate_8h,
                        exchange_time_ms: observation.time,
                    },
                    current_unix_time(),
                )
                .await
                {
                    return;
                }
                state.lock().await.funding.insert(venue, observation);
            }
            Err(error) => {
                tracing::warn!(event = "funding.poll_failed", symbol = %ctx.binance.symbol, venue = venue.as_str(), market = "perpetual", %error, "funding poll failed; stale observations will expire")
            }
        }
    }
}

#[cfg(test)]
fn parse_funding(venue: Venue, rate: &Value, info: &Value, now: u64) -> Option<FundingObservation> {
    match venue {
        Venue::Kraken => crate::exchanges::kraken::ticker(Instrument::Bitcoin, rate).1,
        Venue::Coinbase => crate::exchanges::coinbase::funding(Instrument::Bitcoin, rate),
        Venue::Binance => {
            crate::exchanges::binance::funding::parse_funding(Instrument::Bitcoin, rate, info, now)
        }
        Venue::Bybit => {
            crate::exchanges::bybit::parse_funding(Instrument::Bitcoin, rate, info, now)
        }
        Venue::Okx => crate::exchanges::okx::parse_funding(Instrument::Bitcoin, rate, info, now),
        Venue::Hyperliquid => {
            crate::exchanges::hyperliquid::parse_funding(Instrument::Bitcoin, rate, info, now)
        }
    }
}

async fn fetch_funding(
    client: &reqwest::Client,
    ctx: &MarketContext,
    venue: Venue,
) -> Result<FundingObservation, String> {
    match venue {
        Venue::Kraken => {
            let instrument = ctx.binance.instrument();
            let response = crate::exchanges::http::get(
                client,
                format!(
                    "{}/{}",
                    ctx.aggregation.kraken_ticker_url,
                    instrument.kraken_perp()
                ),
            )
            .await?;
            let (updates, rate) = crate::exchanges::kraken::ticker(instrument, &response);
            super::live::apply_updates(ctx, updates, current_unix_time()).await;
            rate.ok_or_else(|| "invalid Kraken relative funding observation".into())
        }
        Venue::Coinbase => {
            let instrument = ctx.binance.instrument();
            let response = crate::exchanges::http::get(
                client,
                format!(
                    "{}?instrument_name={}",
                    ctx.aggregation.deribit_ticker_url,
                    instrument.deribit_perp()
                ),
            )
            .await?;
            crate::exchanges::coinbase::funding(instrument, &response)
                .ok_or_else(|| "invalid Deribit funding observation".into())
        }
        Venue::Binance => {
            crate::exchanges::binance::funding::fetch_funding(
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

    fn oi(venue: Venue, value_base: f64, fresh: bool) -> VenueOpenInterestSnapshot {
        VenueOpenInterestSnapshot {
            venue,
            value_base,
            fresh,
            age_ms: Some(0),
        }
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
}
