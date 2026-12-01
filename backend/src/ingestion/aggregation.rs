pub use crate::domain::{
    AggregateSnapshot, MarketKind, NormalizedTrade, Venue, VenueOpenInterestSnapshot,
};
use std::collections::BTreeMap;

/// Spot and perpetual prices from healthy venues should remain close even during a severe
/// dislocation. This guard prevents a wrong-symbol subscription from contaminating aggregates.
const MAX_REFERENCE_PRICE_DEVIATION_RATIO: f64 = 0.20;

#[derive(Debug, Clone, Copy, Default)]
struct TimedValue {
    value: f64,
    timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct VenueState {
    spot: TimedValue,
    perpetual: TimedValue,
    open_interest_base: TimedValue,
}

/// Normalized live state shared by all public exchange adapters.
///
/// Perpetual prices are weighted by fresh base-asset open interest for the OI profile.
pub struct MarketAggregator {
    states: BTreeMap<Venue, VenueState>,
    stale_after_ms: u64,
    open_interest_stale_after_ms: u64,
}

impl MarketAggregator {
    #[must_use]
    pub fn new(stale_after_secs: u64, open_interest_stale_after_secs: u64) -> Self {
        let states = Venue::ALL
            .into_iter()
            .map(|venue| (venue, VenueState::default()))
            .collect();
        Self {
            states,
            stale_after_ms: stale_after_secs.saturating_mul(1_000),
            open_interest_stale_after_ms: open_interest_stale_after_secs.saturating_mul(1_000),
        }
    }

    pub fn venue_health(&self, now: u64) -> Vec<crate::domain::VenueHealth> {
        self.states
            .iter()
            .map(|(&venue, state)| {
                let age = |value: TimedValue| {
                    (value.timestamp_ms > 0).then(|| now.saturating_sub(value.timestamp_ms))
                };
                crate::domain::VenueHealth {
                    venue,
                    spot_age_ms: age(state.spot),
                    perpetual_age_ms: age(state.perpetual),
                    open_interest_age_ms: age(state.open_interest_base),
                    spot_fresh: is_fresh(state.spot, now, self.stale_after_ms.max(180_000)),
                    perpetual_fresh: is_fresh(state.perpetual, now, self.stale_after_ms),
                    open_interest_fresh: is_fresh(
                        state.open_interest_base,
                        now,
                        self.open_interest_stale_after_ms,
                    ),
                }
            })
            .collect()
    }

    pub fn record_trade(&mut self, trade: &NormalizedTrade) -> bool {
        if !trade.is_valid() {
            return false;
        }
        let Some(state) = self.states.get_mut(&trade.venue) else {
            return false;
        };
        match trade.market {
            MarketKind::Spot => {
                if trade.timestamp_ms >= state.spot.timestamp_ms {
                    state.spot = TimedValue {
                        value: trade.price,
                        timestamp_ms: trade.timestamp_ms,
                    };
                }
            }
            MarketKind::Perpetual => {
                if trade.timestamp_ms >= state.perpetual.timestamp_ms {
                    state.perpetual = TimedValue {
                        value: trade.price,
                        timestamp_ms: trade.timestamp_ms,
                    };
                }
            }
        }
        true
    }

    pub fn update_open_interest(
        &mut self,
        venue: Venue,
        open_interest_base: f64,
        timestamp_ms: u64,
    ) -> bool {
        if venue.bit() & Venue::PERP_MASK == 0
            || !open_interest_base.is_finite()
            || open_interest_base <= 0.0
            || timestamp_ms == 0
        {
            return false;
        }
        let Some(state) = self.states.get_mut(&venue) else {
            return false;
        };
        if timestamp_ms < state.open_interest_base.timestamp_ms {
            return false;
        }
        state.open_interest_base = TimedValue {
            value: open_interest_base,
            timestamp_ms,
        };
        true
    }

    pub fn update_perpetual_price(&mut self, venue: Venue, price: f64, timestamp_ms: u64) -> bool {
        if !price.is_finite() || price <= 0.0 || timestamp_ms == 0 {
            return false;
        }
        let Some(state) = self.states.get_mut(&venue) else {
            return false;
        };
        if timestamp_ms < state.perpetual.timestamp_ms {
            return false;
        }
        state.perpetual = TimedValue {
            value: price,
            timestamp_ms,
        };
        true
    }

    pub fn snapshot(&mut self, now_ms: u64) -> Option<AggregateSnapshot> {
        let mut fresh_perpetual_prices = self
            .states
            .iter()
            .filter(|(venue, _)| venue.bit() & Venue::PERP_MASK != 0)
            .filter_map(|(_, state)| {
                is_fresh(state.perpetual, now_ms, self.stale_after_ms)
                    .then_some(state.perpetual.value)
            })
            .collect::<Vec<_>>();
        let reference_price = median(&mut fresh_perpetual_prices)?;
        let mut total_oi = 0.0;
        let mut weighted_perp = 0.0;
        let mut weighted_perp_oi = 0.0;
        let mut oi_venues = 0usize;
        let mut perp_venues = 0usize;
        let mut oi_venue_mask = 0u8;
        let mut profile_venue_mask = 0u8;
        for (venue, state) in &self.states {
            // OI is a slowly changing level and several venues publish it much less frequently
            // than prices. Applying the price timeout here makes a quiet, healthy venue appear
            // to close all of its contracts until the next OI update.
            let oi_fresh = is_fresh(
                state.open_interest_base,
                now_ms,
                self.open_interest_stale_after_ms,
            );
            if oi_fresh {
                total_oi += state.open_interest_base.value;
                oi_venues += 1;
                oi_venue_mask |= venue.bit();
            }
            if oi_fresh
                && is_fresh(state.perpetual, now_ms, self.stale_after_ms)
                && price_matches_reference(state.perpetual.value, reference_price)
            {
                weighted_perp += state.perpetual.value * state.open_interest_base.value;
                weighted_perp_oi += state.open_interest_base.value;
                perp_venues += 1;
                profile_venue_mask |= venue.bit();
            }
        }
        if total_oi <= 0.0 || weighted_perp_oi <= 0.0 {
            return None;
        }
        let oi_weighted_perp_price = weighted_perp / weighted_perp_oi;
        if !oi_weighted_perp_price.is_finite() {
            return None;
        }

        let venue_open_interest = self.open_interest_snapshot(now_ms);

        Some(AggregateSnapshot {
            oi_weighted_perp_price,
            open_interest_base: total_oi,
            profile_open_interest_base: weighted_perp_oi,
            perp_venue_count: perp_venues,
            open_interest_venue_count: oi_venues,
            open_interest_venue_mask: oi_venue_mask,
            profile_venue_mask,
            venue_open_interest,
        })
    }

    /// Fresh BTC open interest independent of price/trade availability, sampled at this instant.
    #[must_use]
    pub fn open_interest_snapshot(
        &self,
        now_ms: u64,
    ) -> [VenueOpenInterestSnapshot; Venue::ALL.len()] {
        Venue::ALL.map(|venue| {
            let value = self
                .states
                .get(&venue)
                .map_or(TimedValue::default(), |state| state.open_interest_base);
            VenueOpenInterestSnapshot {
                venue,
                value_base: value.value,
                age_ms: (value.timestamp_ms > 0).then(|| now_ms.saturating_sub(value.timestamp_ms)),
                fresh: is_fresh(value, now_ms, self.open_interest_stale_after_ms),
            }
        })
    }
}

fn is_fresh(value: TimedValue, now_ms: u64, stale_after_ms: u64) -> bool {
    value.value > 0.0
        && value.timestamp_ms > 0
        && value.timestamp_ms <= now_ms
        && now_ms.saturating_sub(value.timestamp_ms) <= stale_after_ms
}

fn price_matches_reference(price: f64, reference: f64) -> bool {
    price.is_finite()
        && reference.is_finite()
        && price > 0.0
        && reference > 0.0
        && ((price / reference) - 1.0).abs() <= MAX_REFERENCE_PRICE_DEVIATION_RATIO
}

fn median(values: &mut Vec<f64>) -> Option<f64> {
    values.retain(|value| value.is_finite() && *value > 0.0);
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        Some((values[middle - 1] + values[middle]) / 2.0)
    } else {
        Some(values[middle])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(
        venue: Venue,
        market: MarketKind,
        price: f64,
        quantity_base: f64,
        timestamp_ms: u64,
    ) -> NormalizedTrade {
        NormalizedTrade {
            id: None,
            count: 1,
            venue,
            market,
            price,
            quantity_base,
            is_buy: true,
            timestamp_ms,
        }
    }

    #[test]
    fn venue_timeout_and_recovery_do_not_create_a_false_oi_wick() {
        use crate::{domain::MetricSource, indicators::candles::EnhancedCandlestickBuilder};
        let now = 180_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        let mut builder = EnhancedCandlestickBuilder::new(60);
        for venue in Venue::ALL {
            aggregate.update_perpetual_price(venue, 80_000.0, now);
            let time = if venue == Venue::Bybit {
                now - 120_000
            } else {
                now
            };
            aggregate.update_open_interest(venue, 50_000.0, time);
        }
        let full = aggregate.snapshot(now).unwrap();
        let candle = builder
            .update_open_interest(
                full.open_interest_base,
                now,
                full.open_interest_venue_mask == Venue::PERP_MASK,
            )
            .unwrap();
        assert_eq!(candle.low, 250_000.0);
        let partial = aggregate.snapshot(now + 1).unwrap();
        assert_eq!(partial.open_interest_base, 200_000.0); // Previous implementation recorded this as the low.
        assert!(builder
            .update_open_interest(
                partial.open_interest_base,
                now + 1,
                partial.open_interest_venue_mask == Venue::PERP_MASK
            )
            .is_none());
        aggregate.update_open_interest(Venue::Bybit, 50_010.0, now + 2);
        let recovered = aggregate.snapshot(now + 2).unwrap();
        let candle = builder
            .update_open_interest(
                recovered.open_interest_base,
                now + 2,
                recovered.open_interest_venue_mask == Venue::PERP_MASK,
            )
            .unwrap();
        assert_eq!(candle.open, 250_000.0);
        assert_eq!(candle.low, 250_000.0);
        assert_eq!(candle.high, 250_010.0);
        assert_eq!(candle.close, 250_010.0);
        assert!(candle.coverage_complete);
        // A minute with no complete sample must not inherit the preceding OI close.
        assert!(builder
            .update_open_interest(250_000.0, 240_000, false)
            .is_none());
        builder.process_trade(
            80_000.0,
            1.0,
            true,
            240_000,
            crate::indicators::candles::TradeType::Perp,
        );
        let row = builder.get_current_candle_data().unwrap();
        assert_eq!(row.open_interest, 0.0);
        assert_eq!(row.open_interest_ohlc, None);
        assert_eq!(row.provenance.open_interest, MetricSource::Unavailable);
    }

    #[test]
    fn aggregates_exactly_the_six_selected_venues() {
        assert_eq!(
            Venue::ALL.map(Venue::as_str),
            [
                "binance",
                "bybit",
                "okx",
                "hyperliquid",
                "coinbase",
                "kraken"
            ]
        );
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        for venue in Venue::ALL {
            assert!(aggregate.record_trade(&trade(venue, MarketKind::Spot, 100.0, 1.0, now)));
            assert!(aggregate.update_perpetual_price(venue, 101.0, now));
            assert_eq!(
                aggregate.update_open_interest(venue, 10.0, now),
                venue != Venue::Coinbase
            );
        }
        let snapshot = aggregate.snapshot(now).unwrap();
        assert_eq!(snapshot.perp_venue_count, 5);
        assert_eq!(snapshot.open_interest_venue_count, 5);
        assert_eq!(snapshot.open_interest_base, 50.0);
        assert_eq!(snapshot.open_interest_venue_mask, Venue::PERP_MASK);
        assert_eq!(snapshot.profile_venue_mask, Venue::PERP_MASK);
    }

    #[test]
    fn perpetual_prices_use_oi_instead_of_cross_venue_volume() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.record_trade(&trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.record_trade(&trade(Venue::Bybit, MarketKind::Spot, 110.0, 999.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 104.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 1.0, now));
        assert!(aggregate.update_perpetual_price(Venue::Bybit, 108.0, now));
        assert!(aggregate.update_open_interest(Venue::Bybit, 3.0, now));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.oi_weighted_perp_price, 107.0);
        assert!((snapshot.open_interest_base - 4.0).abs() < f64::EPSILON);
        assert_eq!(snapshot.perp_venue_count, 2);
        assert_eq!(snapshot.open_interest_venue_count, 2);
        assert_eq!(snapshot.profile_open_interest_base, 4.0);
        assert_eq!(
            snapshot.open_interest_venue_mask,
            snapshot.profile_venue_mask
        );
    }

    #[test]
    fn oi_weights_expire_and_future_observations_are_not_used_for_a_candle() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, now));
        assert!(aggregate.update_open_interest(Venue::Bybit, 20.0, now + 1));
        let current = aggregate.open_interest_snapshot(now);
        assert!(current[0].fresh);
        assert!(!current[1].fresh);
        assert!(aggregate.open_interest_snapshot(now + 1)[1].fresh);
        assert!(!aggregate.open_interest_snapshot(now + 120_001)[0].fresh);
    }

    #[test]
    fn stale_venue_open_interest_is_excluded() {
        let mut aggregate = MarketAggregator::new(10, 10);
        let old = 1_000_000;
        let now = old + 20_000;
        assert!(aggregate.record_trade(&trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, old));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, old));
        assert!(aggregate.snapshot(now).is_none());
    }

    #[test]
    fn profile_uses_only_open_interest_with_a_fresh_venue_price() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.record_trade(&trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, now));
        assert!(aggregate.update_open_interest(Venue::Bybit, 20.0, now));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_base, 30.0);
        assert_eq!(snapshot.profile_open_interest_base, 10.0);
        assert_ne!(
            snapshot.open_interest_venue_mask,
            snapshot.profile_venue_mask
        );
    }

    #[test]
    fn perpetual_indicators_do_not_require_spot_trades() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.update_perpetual_price(Venue::Binance, 80_000.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 100.0, now));
        let snapshot = aggregate.snapshot(now).expect("no spot dependency");
        assert_eq!(snapshot.oi_weighted_perp_price, 80_000.0);
        assert_eq!(snapshot.open_interest_base, 100.0);
    }

    #[test]
    fn open_interest_uses_its_slower_freshness_window() {
        let observed_at = 1_000_000;
        let now = observed_at + 20_000;
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.record_trade(&trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, observed_at));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_base, 10.0);
        assert_eq!(snapshot.open_interest_venue_count, 1);

        assert!(aggregate.snapshot(observed_at + 120_001).is_none());
    }

    #[test]
    fn older_open_interest_cannot_overwrite_a_live_observation() {
        let mut aggregate = MarketAggregator::new(15, 120);
        assert!(aggregate.update_open_interest(Venue::Binance, 100.0, 2_000));
        assert!(!aggregate.update_open_interest(Venue::Binance, 50.0, 1_000));
        assert!(aggregate.record_trade(&trade(
            Venue::Binance,
            MarketKind::Spot,
            100.0,
            1.0,
            2_000
        )));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, 2_000));
        assert!(aggregate.record_trade(&trade(
            Venue::Binance,
            MarketKind::Perpetual,
            99.0,
            1.0,
            1_000
        )));

        let snapshot = aggregate.snapshot(2_000).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_base, 100.0);
        assert_eq!(snapshot.oi_weighted_perp_price, 101.0);
        assert_eq!(snapshot.venue_open_interest[0].value_base, 100.0);
        assert_eq!(snapshot.venue_open_interest[0].age_ms, Some(0));
        assert!(snapshot.venue_open_interest[0].fresh);
    }
}

#[cfg(test)]
mod availability_tests {
    use super::*;
    #[test]
    fn reports_missing_and_stale_feeds_even_without_an_aggregate() {
        let mut aggregate = MarketAggregator::new(15, 120);
        let now = 1_800_000_000_000;
        assert!(aggregate.snapshot(now).is_none());
        let feeds = aggregate.venue_health(now);
        assert_eq!(feeds.len(), 6);
        assert!(feeds
            .iter()
            .all(|feed| !feed.perpetual_fresh && feed.open_interest_age_ms.is_none()));
        aggregate.record_trade(&NormalizedTrade {
            id: None,
            count: 1,
            venue: Venue::Binance,
            market: MarketKind::Spot,
            price: 100.0,
            quantity_base: 1.0,
            is_buy: true,
            timestamp_ms: now,
        });
        aggregate.update_perpetual_price(Venue::Binance, 100.0, now);
        aggregate.update_open_interest(Venue::Binance, 20.0, now);
        let feeds = aggregate.venue_health(now);
        let feed = feeds
            .iter()
            .find(|feed| feed.venue == Venue::Binance)
            .unwrap();
        assert!(feed.spot_fresh && feed.perpetual_fresh && feed.open_interest_fresh);
        let feeds = aggregate.venue_health(now + 180_001);
        let feed = feeds
            .iter()
            .find(|feed| feed.venue == Venue::Binance)
            .unwrap();
        assert!(!feed.spot_fresh && !feed.perpetual_fresh && !feed.open_interest_fresh);
    }
}
