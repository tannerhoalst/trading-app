use crate::math::types::BookBalance;
use std::collections::BTreeMap;

const PRICE_SCALE: f64 = 100_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct DepthLevel {
    pub price: f64,
    pub quantity: f64,
}

impl DepthLevel {
    pub fn new(price: f64, quantity: f64) -> Self {
        Self { price, quantity }
    }
}

#[derive(Debug, Clone)]
pub struct DepthSnapshot {
    pub last_update_id: u64,
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
}

#[derive(Debug, Clone)]
pub struct DepthUpdate {
    pub first_update_id: u64,
    pub final_update_id: u64,
    pub event_time_ms: u64,
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied,
    IgnoredStale,
    NotInitialized,
    SequenceGap { expected: u64, received: u64 },
}

/// Binance spot order book reconstructed from a REST snapshot and diff-depth updates.
#[derive(Debug, Default)]
pub struct LocalOrderBook {
    bids: BTreeMap<u64, f64>,
    asks: BTreeMap<u64, f64>,
    last_update_id: Option<u64>,
}

impl LocalOrderBook {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn replace(&mut self, snapshot: DepthSnapshot) {
        self.bids.clear();
        self.asks.clear();
        apply_levels(&mut self.bids, &snapshot.bids);
        apply_levels(&mut self.asks, &snapshot.asks);
        self.last_update_id = Some(snapshot.last_update_id);
    }

    pub fn apply(&mut self, update: &DepthUpdate) -> ApplyOutcome {
        let Some(last_update_id) = self.last_update_id else {
            return ApplyOutcome::NotInitialized;
        };

        if update.final_update_id <= last_update_id {
            return ApplyOutcome::IgnoredStale;
        }

        let expected = last_update_id.saturating_add(1);
        if update.first_update_id > expected {
            return ApplyOutcome::SequenceGap {
                expected,
                received: update.first_update_id,
            };
        }

        apply_levels(&mut self.bids, &update.bids);
        apply_levels(&mut self.asks, &update.asks);
        self.last_update_id = Some(update.final_update_id);
        ApplyOutcome::Applied
    }

    #[must_use]
    pub fn balance(&self, range_pct: f64) -> Option<BookBalance> {
        let best_bid = self
            .bids
            .last_key_value()
            .map(|(price, _)| key_to_price(*price))?;
        let best_ask = self
            .asks
            .first_key_value()
            .map(|(price, _)| key_to_price(*price))?;
        if best_bid <= 0.0 || best_ask <= 0.0 || best_bid > best_ask {
            return None;
        }

        let mid_price = (best_bid + best_ask) / 2.0;
        let range_fraction = range_pct / 100.0;
        let minimum_bid = mid_price * (1.0 - range_fraction);
        let maximum_ask = mid_price * (1.0 + range_fraction);

        let total_bid_value = self
            .bids
            .iter()
            .rev()
            .map(|(price, quantity)| (key_to_price(*price), quantity))
            .take_while(|(price, _)| *price >= minimum_bid)
            .map(|(price, quantity)| price * quantity)
            .sum::<f64>();

        let total_ask_value = self
            .asks
            .iter()
            .map(|(price, quantity)| (key_to_price(*price), quantity))
            .take_while(|(price, _)| *price <= maximum_ask)
            .map(|(price, quantity)| price * quantity)
            .sum::<f64>();

        let total_value = total_bid_value + total_ask_value;
        let balance_pct = if total_value > 0.0 {
            (total_bid_value - total_ask_value) / total_value * 100.0
        } else {
            0.0
        };

        Some(BookBalance {
            balance_pct,
            total_bid_value,
            total_ask_value,
            mid_price,
        })
    }

    #[must_use]
    pub fn last_update_id(&self) -> Option<u64> {
        self.last_update_id
    }
}

fn apply_levels(side: &mut BTreeMap<u64, f64>, levels: &[DepthLevel]) {
    for level in levels {
        if !level.price.is_finite()
            || !level.quantity.is_finite()
            || level.price <= 0.0
            || level.quantity < 0.0
        {
            continue;
        }

        let key = price_to_key(level.price);
        if level.quantity == 0.0 {
            let _ = side.remove(&key);
        } else {
            let _ = side.insert(key, level.quantity);
        }
    }
}

fn price_to_key(price: f64) -> u64 {
    (price * PRICE_SCALE).round() as u64
}

fn key_to_price(key: u64) -> f64 {
    key as f64 / PRICE_SCALE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> DepthSnapshot {
        DepthSnapshot {
            last_update_id: 100,
            bids: vec![
                DepthLevel::new(99.0, 2.0),
                DepthLevel::new(95.0, 4.0),
                DepthLevel::new(90.0, 100.0),
            ],
            asks: vec![
                DepthLevel::new(101.0, 1.0),
                DepthLevel::new(105.0, 3.0),
                DepthLevel::new(110.0, 100.0),
            ],
        }
    }

    #[test]
    fn computes_notional_balance_inside_range() {
        let mut book = LocalOrderBook::new();
        book.replace(snapshot());

        let balance = book.balance(5.0).unwrap();
        assert_eq!(balance.mid_price, 100.0);
        assert_eq!(balance.total_bid_value, 99.0 * 2.0 + 95.0 * 4.0);
        assert_eq!(balance.total_ask_value, 101.0 + 105.0 * 3.0);
        assert!(balance.balance_pct > 0.0);
    }

    #[test]
    fn applies_overlap_and_removes_zero_quantity_levels() {
        let mut book = LocalOrderBook::new();
        book.replace(snapshot());
        let update = DepthUpdate {
            first_update_id: 100,
            final_update_id: 102,
            event_time_ms: 1_700_000_000_000,
            bids: vec![DepthLevel::new(99.0, 0.0), DepthLevel::new(98.0, 5.0)],
            asks: vec![DepthLevel::new(101.0, 2.0)],
        };

        assert_eq!(book.apply(&update), ApplyOutcome::Applied);
        assert_eq!(book.last_update_id(), Some(102));
        let balance = book.balance(5.0).unwrap();
        assert_eq!(balance.mid_price, 99.5);
        assert_eq!(balance.total_bid_value, 98.0 * 5.0 + 95.0 * 4.0);
        assert_eq!(balance.total_ask_value, 101.0 * 2.0);
    }

    #[test]
    fn rejects_sequence_gaps_without_mutating_book() {
        let mut book = LocalOrderBook::new();
        book.replace(snapshot());
        let update = DepthUpdate {
            first_update_id: 102,
            final_update_id: 103,
            event_time_ms: 1_700_000_000_000,
            bids: vec![DepthLevel::new(99.0, 9.0)],
            asks: vec![],
        };

        assert_eq!(
            book.apply(&update),
            ApplyOutcome::SequenceGap {
                expected: 101,
                received: 102,
            }
        );
        assert_eq!(book.last_update_id(), Some(100));
        assert_eq!(
            book.balance(5.0).unwrap().total_bid_value,
            99.0 * 2.0 + 95.0 * 4.0
        );
    }
}
