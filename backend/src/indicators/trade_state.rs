//! Bounded trade identity and observed feed coverage. A connected socket is not a proof
//! of exchange completeness: explicit gaps always invalidate the affected minutes.
use crate::domain::{MarketKind, NormalizedTrade, Venue};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub const LATENESS_MS: u64 = 120_000;
const RETAIN_MS: u64 = LATENESS_MS + 120_000;
const MAX_IDS: usize = 500_000;

type Fingerprint = (u64, u64, u64, bool, u64);
#[derive(Debug, Default)]
struct Feed {
    since: Option<u64>,
    through: u64,
    intervals: VecDeque<(u64, u64)>,
    gaps: VecDeque<(u64, u64)>,
    last_sequence: Option<(u64, u64)>,
}
#[derive(Debug, Default)]
pub struct TradeState {
    feeds: [Feed; Venue::ALL.len() * 2],
    seen: BTreeMap<u64, HashMap<(usize, String), Fingerprint>>,
    ids: usize,
    invalidated: BTreeMap<u64, u16>,
}
impl TradeState {
    fn index(venue: Venue, market: MarketKind) -> usize {
        venue as usize * 2 + usize::from(market == MarketKind::Spot)
    }
    pub fn connected(&mut self, venue: Venue, market: MarketKind, now: u64) {
        let f = &mut self.feeds[Self::index(venue, market)];
        f.since.get_or_insert(now);
        f.through = f.through.max(now);
    }
    pub fn heartbeat(&mut self, venue: Venue, market: MarketKind, now: u64) {
        let f = &mut self.feeds[Self::index(venue, market)];
        if f.since.is_some() {
            f.through = f.through.max(now);
        }
    }
    pub fn disconnected(&mut self, venue: Venue, market: MarketKind, now: u64) {
        let index = Self::index(venue, market);
        let f = &mut self.feeds[index];
        if let Some(start) = f.since.take() {
            f.intervals.push_back((start, f.through));
        }
        let from = f
            .through
            .saturating_sub(LATENESS_MS)
            .max(now.saturating_sub(RETAIN_MS));
        self.gap(venue, market, from, now);
    }
    pub fn gap(&mut self, venue: Venue, market: MarketKind, from: u64, to: u64) {
        let to = to.max(from);
        let gaps = &mut self.feeds[Self::index(venue, market)].gaps;
        // Coverage is minute-granular. Coalesce nearby failures so rejecting a
        // burst at the identity limit cannot itself create an unbounded log.
        if let Some((start, end)) = gaps.back_mut().filter(|(start, end)| {
            from <= end.saturating_add(60_000) && to.saturating_add(60_000) >= *start
        }) {
            *start = (*start).min(from);
            *end = (*end).max(to);
        } else {
            gaps.push_back((from, to));
        }
        while gaps.len() > 32 {
            let (start, end) = gaps.pop_front().unwrap();
            let next = gaps.front_mut().unwrap();
            next.0 = next.0.min(start);
            next.1 = next.1.max(end);
        }
        // Retain the original affected minute plus the bounded recent window.
        let bit = 1 << Self::index(venue, market);
        *self.invalidated.entry(from / 60_000 * 60).or_default() |= bit;
        for minute in (from.max(to.saturating_sub(RETAIN_MS)) / 60_000..=to / 60_000).take(6) {
            *self.invalidated.entry(minute * 60).or_default() |= bit;
        }
    }
    pub fn mask(&self, start: u64, end: u64) -> u16 {
        self.feeds.iter().enumerate().fold(0, |mask, (i, f)| {
            let observed = f.since.is_some_and(|s| s <= start && f.through >= end)
                || f.intervals.iter().any(|&(s, e)| s <= start && e >= end);
            let gap = f.gaps.iter().any(|&(s, e)| s < end && e >= start);
            mask | if observed && !gap {
                (1 << i) & Venue::TRADE_MASK
            } else {
                0
            }
        })
    }
    pub fn take_invalidated(&mut self) -> BTreeMap<u64, u16> {
        std::mem::take(&mut self.invalidated)
    }
    pub fn prune(&mut self, now: u64) {
        let cutoff = now.saturating_sub(RETAIN_MS);
        while self
            .seen
            .first_key_value()
            .is_some_and(|(&minute, _)| minute + 60_000 < cutoff)
        {
            if let Some((_, ids)) = self.seen.pop_first() {
                self.ids -= ids.len();
            }
        }
        for f in &mut self.feeds {
            f.intervals.retain(|&(_, e)| e >= cutoff);
            f.gaps.retain(|&(_, e)| e >= cutoff);
        }
    }
    /// Returns false for replays and invalid identities. Conflicting IDs invalidate coverage.
    pub fn accept(&mut self, trade: &NormalizedTrade, now: u64) -> bool {
        self.prune(now);
        let index = Self::index(trade.venue, trade.market);
        let Some(id) = trade.id.as_ref().filter(|s| !s.is_empty() && s.len() <= 96) else {
            self.gap(trade.venue, trade.market, trade.timestamp_ms, now);
            metrics::counter!("live_trade_rejections_total", "reason" => "missing_identity")
                .increment(1);
            return false;
        };
        let fingerprint = (
            trade.timestamp_ms,
            trade.price.to_bits(),
            trade.quantity_base.to_bits(),
            trade.is_buy,
            trade.count,
        );
        // IDs span minute boundaries; Hyperliquid's ID includes block time in its adapter.
        for ids in self.seen.values() {
            if let Some(old) = ids.get(&(index, id.clone())) {
                if *old != fingerprint {
                    let from = old.0.min(trade.timestamp_ms);
                    self.gap(trade.venue, trade.market, from, now);
                    metrics::counter!("live_trade_rejections_total", "reason" => "conflicting_identity").increment(1);
                } else {
                    metrics::counter!("live_trade_rejections_total", "reason" => "duplicate")
                        .increment(1);
                }
                return false;
            }
        }
        if self.ids >= MAX_IDS {
            self.gap(trade.venue, trade.market, trade.timestamp_ms, now);
            metrics::counter!("live_trade_rejections_total", "reason" => "identity_capacity")
                .increment(1);
            return false;
        }
        if trade.venue == Venue::Binance
            || trade.venue == Venue::Kraken
            || (trade.venue == Venue::Coinbase && trade.market == MarketKind::Spot)
        {
            if let Ok(sequence) = id.parse::<u64>() {
                if let Some((last, time)) = self.feeds[index].last_sequence {
                    if sequence > last.saturating_add(1) {
                        self.gap(
                            trade.venue,
                            trade.market,
                            time.min(trade.timestamp_ms),
                            time.max(trade.timestamp_ms),
                        );
                        metrics::counter!("live_trade_gaps_total", "venue" => trade.venue.as_str())
                            .increment(1);
                    }
                }
                let f = &mut self.feeds[index];
                if f.last_sequence.is_none_or(|(last, _)| sequence > last) {
                    f.last_sequence = Some((sequence, trade.timestamp_ms));
                }
            }
        }
        self.seen
            .entry(trade.timestamp_ms / 60_000 * 60_000)
            .or_default()
            .insert((index, id.clone()), fingerprint);
        self.ids += 1;
        true
    }
}
