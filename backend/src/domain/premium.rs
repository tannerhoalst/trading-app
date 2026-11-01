//! Mark/index price spread, separate from exchange funding-premium formulas.
use super::{Venue, VenueOpenInterestSnapshot};
use serde::{Deserialize, Serialize};

pub(crate) const MAX_PRICE_AGE_MS: u64 = 60_000;
const MAX_PAIR_SKEW_MS: u64 = 5_000;
pub(crate) const SAMPLE_MS: u64 = 5_000;
pub(crate) const SAMPLES_PER_MINUTE: usize = 12;

pub(crate) fn sample_slot(time: u64) -> usize {
    ((time % 60_000) / SAMPLE_MS) as usize
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct PremiumObservation {
    pub mark_price: f64,
    pub index_price: f64,
    pub mark_time: u64,
    pub index_time: u64,
}

impl PremiumObservation {
    pub(crate) fn new(
        mark_price: f64,
        index_price: f64,
        mark_time: u64,
        index_time: u64,
    ) -> Option<Self> {
        let value = Self {
            mark_price,
            index_price,
            mark_time,
            index_time,
        };
        value.ratio().map(|_| value)
    }

    pub(crate) fn ratio(self) -> Option<f64> {
        if !self.mark_price.is_finite()
            || !self.index_price.is_finite()
            || self.mark_price <= 0.0
            || self.index_price <= 0.0
            || self.mark_time == 0
            || self.index_time == 0
            || self.mark_time.abs_diff(self.index_time) > MAX_PAIR_SKEW_MS
        {
            return None;
        }
        let ratio = self.mark_price / self.index_price - 1.0;
        ratio.is_finite().then_some(ratio)
    }

    pub(crate) fn fresh(self, now: u64) -> bool {
        self.ratio().is_some()
            && [self.mark_time, self.index_time]
                .into_iter()
                .all(|time| time <= now && now - time <= MAX_PRICE_AGE_MS)
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
pub struct PremiumComponent {
    #[serde(flatten)]
    pub observation: PremiumObservation,
    /// Single-sided base-asset open interest used as the weight.
    pub open_interest: f64,
    pub open_interest_time: u64,
    pub premium: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PremiumSnapshot {
    pub value: Option<f64>,
    pub venues: u8,
    pub components: [Option<PremiumComponent>; 4],
}

/// One observation per five-second slot, matching the price poll cadence.
/// Replacing the forming slot avoids giving repeated publisher ticks extra weight.
#[derive(Default)]
pub(crate) struct PremiumAverage {
    slots: [Option<PremiumSnapshot>; SAMPLES_PER_MINUTE],
    coverage_changed: bool,
}

impl PremiumAverage {
    pub(crate) fn observe(&mut self, now: u64, snapshot: PremiumSnapshot) {
        let slot = &mut self.slots[sample_slot(now)];
        self.coverage_changed |= slot.is_some_and(|old| old.venues != snapshot.venues);
        *slot = Some(snapshot);
    }

    pub(crate) fn apply(&self, metrics: &mut super::DerivativeMetrics) {
        let mut sum = 0.0;
        let mut count = 0;
        let mut venues = 0;
        let mut previous = None;
        let mut changed = self.coverage_changed;
        let mut components = [None; 4];
        let last = self.slots.iter().rposition(Option::is_some);
        for slot in self.slots.iter().take(last.map_or(0, |i| i + 1)) {
            let mask = slot.map_or(0, |s| s.venues);
            if let Some(old) = previous {
                changed |= old != mask;
            }
            previous = Some(mask);
            if let Some(snapshot) = slot.filter(|s| s.value.is_some()) {
                sum += snapshot.value.expect("available sample");
                count += 1;
                venues |= snapshot.venues;
                components = snapshot.components;
            }
        }
        metrics.premium_index = (count > 0).then(|| sum / f64::from(count));
        metrics.premium_samples = count;
        metrics.premium_venues = venues;
        metrics.premium_components = components;
        metrics.premium_coverage_changed = changed;
    }
}

/// OI inputs follow the existing collector/archive convention: Bybit's legacy
/// openInterest includes both sides, all other venues count each contract once.
pub(crate) fn aggregate(
    now: u64,
    observations: &[Option<PremiumObservation>; 4],
    open_interest: &[VenueOpenInterestSnapshot],
) -> PremiumSnapshot {
    let mut result = PremiumSnapshot::default();
    let (mut sum, mut weight) = (0.0, 0.0);
    for oi in open_interest {
        let Some(observation) = observations[oi.venue as usize].filter(|p| p.fresh(now)) else {
            continue;
        };
        let Some(age) = oi.age_ms.filter(|age| *age <= now) else {
            continue;
        };
        if !oi.fresh || !oi.value_base.is_finite() || oi.value_base <= 0.0 {
            continue;
        }
        let base = oi.value_base / if oi.venue == Venue::Bybit { 2.0 } else { 1.0 };
        let premium = observation.ratio().expect("validated price pair");
        sum += base * premium;
        weight += base;
        result.venues |= oi.venue.bit();
        result.components[oi.venue as usize] = Some(PremiumComponent {
            observation,
            open_interest: base,
            open_interest_time: now - age,
            premium,
        });
    }
    let value = sum / weight;
    if weight > 0.0 && weight.is_finite() && value.is_finite() {
        result.value = Some(value);
        result
    } else {
        PremiumSnapshot::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candle_average_replaces_forming_slots_and_excludes_missing_samples() {
        let mut average = PremiumAverage::default();
        let mut metrics = super::super::DerivativeMetrics::default();
        let snapshot = |value| PremiumSnapshot {
            value: Some(value),
            venues: 1,
            ..Default::default()
        };
        average.observe(120_000, snapshot(-0.02));
        average.observe(125_000, snapshot(0.04));
        average.apply(&mut metrics);
        assert!((metrics.premium_index.unwrap() - 0.01).abs() < 1e-12);
        assert_eq!(metrics.premium_samples, 2);
        average.observe(129_000, snapshot(0.02));
        average.observe(130_000, PremiumSnapshot::default());
        average.apply(&mut metrics);
        assert_eq!(metrics.premium_index, Some(0.0));
        assert_eq!(metrics.premium_samples, 2);
        assert!(metrics.premium_coverage_changed);
        assert_eq!(metrics.premium_venues, 1);
    }
    #[test]
    fn weighted_ratio_normalizes_bybit_and_rejects_stale_or_invalid_inputs() {
        let now = 1_000_000;
        let mut prices = [None; 4];
        prices[0] = PremiumObservation::new(101.0, 100.0, now, now);
        prices[1] = PremiumObservation::new(99.0, 100.0, now, now);
        let mut oi = Venue::ALL.map(|venue| VenueOpenInterestSnapshot {
            venue,
            value_base: if venue == Venue::Bybit { 600.0 } else { 100.0 },
            age_ms: Some(1_000),
            fresh: true,
        });
        let result = aggregate(now, &prices, &oi);
        assert!((result.value.unwrap() + 0.005).abs() < 1e-12);
        assert_eq!(result.venues, 3);
        assert_eq!(result.components[1].unwrap().open_interest, 300.0);
        assert_eq!(
            result.components[1].unwrap().open_interest_time,
            now - 1_000
        );
        oi[1].fresh = false;
        assert_eq!(aggregate(now, &prices, &oi).venues, 1);
        assert!(aggregate(now + MAX_PRICE_AGE_MS + 1, &prices, &oi)
            .value
            .is_none());
        assert!(aggregate(now - 1, &prices, &oi).value.is_none());
        oi[0].value_base = f64::NAN;
        assert!(aggregate(now, &prices, &oi).value.is_none());
        for (mark, index) in [(1.0, 0.0), (f64::NAN, 1.0), (-1.0, 1.0)] {
            assert!(PremiumObservation::new(mark, index, now, now).is_none());
        }
        assert!(PremiumObservation::new(1.0, 1.0, now, now - 5_001).is_none());
        assert_eq!(
            PremiumObservation::new(1.0, 1.0, now, now).unwrap().ratio(),
            Some(0.0)
        );
    }
}
