use std::collections::BTreeMap;

/// BTC spot and perpetual prices from healthy venues should remain close even during a severe
/// dislocation. This guard prevents a wrong-symbol subscription from contaminating aggregates.
const MAX_REFERENCE_PRICE_DEVIATION_RATIO: f64 = 0.20;

#[derive(Debug, Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Venue {
    Binance,
    Bybit,
    Okx,
    Hyperliquid,
}

impl Venue {
    pub const ALL: [Self; 4] = [Self::Binance, Self::Bybit, Self::Okx, Self::Hyperliquid];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Binance => "binance",
            Self::Bybit => "bybit",
            Self::Okx => "okx",
            Self::Hyperliquid => "hyperliquid",
        }
    }

    #[must_use]
    pub const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum MarketKind {
    Spot,
    Perpetual,
}

#[derive(Debug, Clone, Copy)]
pub struct NormalizedTrade {
    pub venue: Venue,
    pub market: MarketKind,
    pub price: f64,
    pub quantity_btc: f64,
    pub is_buy: bool,
    pub timestamp_ms: u64,
}

impl NormalizedTrade {
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.price.is_finite()
            && self.quantity_btc.is_finite()
            && self.price > 0.0
            && self.quantity_btc > 0.0
            && self.timestamp_ms > 0
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TimedValue {
    value: f64,
    timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct VenueState {
    spot: TimedValue,
    perpetual: TimedValue,
    open_interest_btc: TimedValue,
}

#[derive(Debug, Clone, Copy, Default)]
struct SpotBucket {
    base_volume_btc: f64,
    quote_volume: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct AggregateSnapshot {
    pub spot_vwap: f64,
    pub oi_weighted_perp_price: f64,
    /// OI-weighted mean squared venue price for deviation-band moments.
    pub perp_price_second_moment: f64,
    pub open_interest_btc: f64,
    /// OI represented by venues that also have a fresh perpetual price for profile placement.
    pub profile_open_interest_btc: f64,
    pub premium_basis_bps: f64,
    pub spot_venue_count: usize,
    pub perp_venue_count: usize,
    pub open_interest_venue_count: usize,
    pub open_interest_venue_mask: u8,
    pub profile_venue_mask: u8,
    pub venue_open_interest: [VenueOpenInterestSnapshot; Venue::ALL.len()],
}

#[derive(Debug, Clone, Copy)]
pub struct VenueOpenInterestSnapshot {
    pub venue: Venue,
    pub value_btc: f64,
    pub age_ms: Option<u64>,
    pub fresh: bool,
}

/// Normalized live state shared by all public exchange adapters.
///
/// Each venue's rolling spot VWAP and latest perpetual price are weighted by fresh BTC open
/// interest. Trade volume only weights trades within an individual venue's spot VWAP.
pub struct MarketAggregator {
    states: BTreeMap<Venue, VenueState>,
    spot_buckets: BTreeMap<(u64, Venue), SpotBucket>,
    spot_vwap_window_ms: u64,
    stale_after_ms: u64,
    open_interest_stale_after_ms: u64,
}

impl MarketAggregator {
    #[must_use]
    pub fn new(
        spot_vwap_window_secs: u64,
        stale_after_secs: u64,
        open_interest_stale_after_secs: u64,
    ) -> Self {
        let states = Venue::ALL
            .into_iter()
            .map(|venue| (venue, VenueState::default()))
            .collect();
        Self {
            states,
            spot_buckets: BTreeMap::new(),
            spot_vwap_window_ms: spot_vwap_window_secs.saturating_mul(1_000),
            stale_after_ms: stale_after_secs.saturating_mul(1_000),
            open_interest_stale_after_ms: open_interest_stale_after_secs.saturating_mul(1_000),
        }
    }

    pub fn record_trade(&mut self, trade: NormalizedTrade) -> bool {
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
                let second = trade.timestamp_ms / 1_000;
                let bucket = self.spot_buckets.entry((second, trade.venue)).or_default();
                bucket.base_volume_btc += trade.quantity_btc;
                bucket.quote_volume += trade.price * trade.quantity_btc;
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
        self.prune_spot_buckets(trade.timestamp_ms);
        true
    }

    pub fn update_open_interest(
        &mut self,
        venue: Venue,
        open_interest_btc: f64,
        timestamp_ms: u64,
    ) -> bool {
        if !open_interest_btc.is_finite() || open_interest_btc <= 0.0 || timestamp_ms == 0 {
            return false;
        }
        let Some(state) = self.states.get_mut(&venue) else {
            return false;
        };
        if timestamp_ms < state.open_interest_btc.timestamp_ms {
            return false;
        }
        state.open_interest_btc = TimedValue {
            value: open_interest_btc,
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
        self.prune_spot_buckets(now_ms);
        let mut fresh_perpetual_prices = self
            .states
            .values()
            .filter_map(|state| {
                is_fresh(state.perpetual, now_ms, self.stale_after_ms)
                    .then_some(state.perpetual.value)
            })
            .collect::<Vec<_>>();
        let btc_reference_price = median(&mut fresh_perpetual_prices)?;
        let cutoff_ms = now_ms.saturating_sub(self.spot_vwap_window_ms);
        let cutoff_second = cutoff_ms / 1_000;
        let mut venue_spot = BTreeMap::<Venue, SpotBucket>::new();
        for (&(second, venue), bucket) in self.spot_buckets.range((cutoff_second, Venue::Binance)..)
        {
            if second.saturating_mul(1_000) > now_ms {
                continue;
            }
            let Some(state) = self.states.get(&venue) else {
                continue;
            };
            if !is_fresh(state.spot, now_ms, self.stale_after_ms)
                || !price_matches_reference(state.spot.value, btc_reference_price)
                || !is_fresh(
                    state.open_interest_btc,
                    now_ms,
                    self.open_interest_stale_after_ms,
                )
            {
                continue;
            }
            let total = venue_spot.entry(venue).or_default();
            total.base_volume_btc += bucket.base_volume_btc;
            total.quote_volume += bucket.quote_volume;
        }
        let mut spot_weight = 0.0;
        let mut spot_weighted_price = 0.0;
        for (venue, bucket) in &venue_spot {
            let oi = self.states[venue].open_interest_btc.value;
            if bucket.base_volume_btc > 0.0 {
                spot_weighted_price += (bucket.quote_volume / bucket.base_volume_btc) * oi;
                spot_weight += oi;
            }
        }
        if spot_weight <= 0.0 {
            return None;
        }
        let spot_vwap = spot_weighted_price / spot_weight;

        let mut total_oi = 0.0;
        let mut weighted_perp = 0.0;
        let mut weighted_perp_squared = 0.0;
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
                state.open_interest_btc,
                now_ms,
                self.open_interest_stale_after_ms,
            );
            if oi_fresh {
                total_oi += state.open_interest_btc.value;
                oi_venues += 1;
                oi_venue_mask |= venue.bit();
            }
            if oi_fresh
                && is_fresh(state.perpetual, now_ms, self.stale_after_ms)
                && price_matches_reference(state.perpetual.value, btc_reference_price)
            {
                weighted_perp += state.perpetual.value * state.open_interest_btc.value;
                weighted_perp_squared +=
                    state.perpetual.value.powi(2) * state.open_interest_btc.value;
                weighted_perp_oi += state.open_interest_btc.value;
                perp_venues += 1;
                profile_venue_mask |= venue.bit();
            }
        }
        if total_oi <= 0.0 || weighted_perp_oi <= 0.0 {
            return None;
        }
        let oi_weighted_perp_price = weighted_perp / weighted_perp_oi;
        let premium_basis_bps = (oi_weighted_perp_price / spot_vwap - 1.0) * 10_000.0;
        if !spot_vwap.is_finite()
            || !oi_weighted_perp_price.is_finite()
            || !premium_basis_bps.is_finite()
            || !weighted_perp_squared.is_finite()
        {
            return None;
        }

        let venue_open_interest = self.open_interest_snapshot(now_ms);

        Some(AggregateSnapshot {
            spot_vwap,
            oi_weighted_perp_price,
            perp_price_second_moment: weighted_perp_squared / weighted_perp_oi,
            open_interest_btc: total_oi,
            profile_open_interest_btc: weighted_perp_oi,
            premium_basis_bps,
            spot_venue_count: venue_spot.len(),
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
                .map_or(TimedValue::default(), |state| state.open_interest_btc);
            VenueOpenInterestSnapshot {
                venue,
                value_btc: value.value,
                age_ms: (value.timestamp_ms > 0).then(|| now_ms.saturating_sub(value.timestamp_ms)),
                fresh: is_fresh(value, now_ms, self.open_interest_stale_after_ms),
            }
        })
    }

    fn prune_spot_buckets(&mut self, now_ms: u64) {
        let oldest_second =
            now_ms.saturating_sub(self.spot_vwap_window_ms.saturating_add(1_000)) / 1_000;
        self.spot_buckets
            .retain(|(second, _), _| *second >= oldest_second);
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
    if values.len() % 2 == 0 {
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
        quantity_btc: f64,
        timestamp_ms: u64,
    ) -> NormalizedTrade {
        NormalizedTrade {
            venue,
            market,
            price,
            quantity_btc,
            is_buy: true,
            timestamp_ms,
        }
    }

    #[test]
    fn aggregates_exactly_the_four_selected_venues() {
        assert_eq!(
            Venue::ALL.map(Venue::as_str),
            ["binance", "bybit", "okx", "hyperliquid"]
        );
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        for venue in Venue::ALL {
            assert!(aggregate.record_trade(trade(venue, MarketKind::Spot, 100.0, 1.0, now)));
            assert!(aggregate.update_perpetual_price(venue, 101.0, now));
            assert!(aggregate.update_open_interest(venue, 10.0, now));
        }
        let snapshot = aggregate.snapshot(now).unwrap();
        assert_eq!(snapshot.spot_venue_count, 4);
        assert_eq!(snapshot.perp_venue_count, 4);
        assert_eq!(snapshot.open_interest_venue_count, 4);
        assert_eq!(snapshot.open_interest_btc, 40.0);
        assert_eq!(snapshot.open_interest_venue_mask, 15);
        assert_eq!(snapshot.profile_venue_mask, 15);
    }

    #[test]
    fn spot_and_perpetual_prices_use_oi_instead_of_cross_venue_volume() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        assert!(aggregate.record_trade(trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.record_trade(trade(Venue::Bybit, MarketKind::Spot, 110.0, 999.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 104.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 1.0, now));
        assert!(aggregate.update_perpetual_price(Venue::Bybit, 108.0, now));
        assert!(aggregate.update_open_interest(Venue::Bybit, 3.0, now));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.spot_vwap, 107.5);
        assert_eq!(snapshot.oi_weighted_perp_price, 107.0);
        assert!((snapshot.open_interest_btc - 4.0).abs() < f64::EPSILON);
        assert!((snapshot.premium_basis_bps - (-46.511_627_906_976_93)).abs() < 1e-9);
        assert_eq!(snapshot.spot_venue_count, 2);
        assert_eq!(snapshot.perp_venue_count, 2);
        assert_eq!(snapshot.open_interest_venue_count, 2);
        assert_eq!(snapshot.profile_open_interest_btc, 4.0);
        assert_eq!(
            snapshot.open_interest_venue_mask,
            snapshot.profile_venue_mask
        );
    }

    #[test]
    fn oi_weights_expire_and_future_observations_are_not_used_for_a_candle() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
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
        let mut aggregate = MarketAggregator::new(60, 10, 10);
        let old = 1_000_000;
        let now = old + 20_000;
        assert!(aggregate.record_trade(trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, old));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, old));
        assert!(aggregate.snapshot(now).is_none());
    }

    #[test]
    fn profile_uses_only_open_interest_with_a_fresh_venue_price() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        assert!(aggregate.record_trade(trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, now));
        assert!(aggregate.update_open_interest(Venue::Bybit, 20.0, now));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_btc, 30.0);
        assert_eq!(snapshot.profile_open_interest_btc, 10.0);
        assert_ne!(
            snapshot.open_interest_venue_mask,
            snapshot.profile_venue_mask
        );
    }

    #[test]
    fn wrong_symbol_spot_price_cannot_corrupt_premium() {
        let now = 1_000_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        assert!(aggregate.record_trade(trade(
            Venue::Binance,
            MarketKind::Spot,
            80_000.0,
            1.0,
            now
        )));
        // Simulates accidentally subscribing to HYPE/USDC as though it were BTC/USDC.
        assert!(aggregate.record_trade(trade(
            Venue::Hyperliquid,
            MarketKind::Spot,
            30.0,
            10_000.0,
            now
        )));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 79_960.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 100.0, now));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.spot_vwap, 80_000.0);
        assert_eq!(snapshot.spot_venue_count, 1);
        assert!((snapshot.premium_basis_bps - (-5.0)).abs() < 1e-9);
    }

    #[test]
    fn open_interest_uses_its_slower_freshness_window() {
        let observed_at = 1_000_000;
        let now = observed_at + 20_000;
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        assert!(aggregate.record_trade(trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, now)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, now));
        assert!(aggregate.update_open_interest(Venue::Binance, 10.0, observed_at));

        let snapshot = aggregate.snapshot(now).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_btc, 10.0);
        assert_eq!(snapshot.open_interest_venue_count, 1);

        assert!(aggregate.snapshot(observed_at + 120_001).is_none());
    }

    #[test]
    fn older_open_interest_cannot_overwrite_a_live_observation() {
        let mut aggregate = MarketAggregator::new(60, 15, 120);
        assert!(aggregate.update_open_interest(Venue::Binance, 100.0, 2_000));
        assert!(!aggregate.update_open_interest(Venue::Binance, 50.0, 1_000));
        assert!(aggregate.record_trade(trade(Venue::Binance, MarketKind::Spot, 100.0, 1.0, 2_000)));
        assert!(aggregate.update_perpetual_price(Venue::Binance, 101.0, 2_000));
        assert!(aggregate.record_trade(trade(
            Venue::Binance,
            MarketKind::Perpetual,
            99.0,
            1.0,
            1_000
        )));

        let snapshot = aggregate.snapshot(2_000).expect("aggregate snapshot");
        assert_eq!(snapshot.open_interest_btc, 100.0);
        assert_eq!(snapshot.oi_weighted_perp_price, 101.0);
        assert_eq!(snapshot.venue_open_interest[0].value_btc, 100.0);
        assert_eq!(snapshot.venue_open_interest[0].age_ms, Some(0));
        assert!(snapshot.venue_open_interest[0].fresh);
    }
}
