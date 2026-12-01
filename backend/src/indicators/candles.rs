use crate::domain::{
    Candle, DataProvenance, MetricSource, OpenInterestOhlc, TotalData, TradeDelta,
};
use chrono::{DateTime, Datelike, Days, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub const INDICATOR_CHECKPOINT_SCHEMA_VERSION: u16 = 6;

#[derive(Debug, Clone)]
pub struct IndicatorConfig {
    pub weekly_session_start_utc: NaiveTime,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        Self {
            weekly_session_start_utc: NaiveTime::from_hms_opt(13, 30, 0).unwrap_or_default(),
        }
    }
}

pub(crate) fn weekly_session_anchor_ms(timestamp_ms: u64, session_start: NaiveTime) -> u64 {
    let timestamp = i64::try_from(timestamp_ms).unwrap_or(i64::MAX);
    let current = DateTime::<Utc>::from_timestamp_millis(timestamp).unwrap_or(DateTime::UNIX_EPOCH);
    let monday = current
        .date_naive()
        .checked_sub_days(Days::new(u64::from(
            current.weekday().num_days_from_monday(),
        )))
        .unwrap_or(current.date_naive());
    let mut anchor = monday.and_time(session_start).and_utc();
    if current < anchor {
        anchor = anchor.checked_sub_days(Days::new(7)).unwrap_or(anchor);
    }
    u64::try_from(anchor.timestamp_millis()).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndicatorCheckpoint {
    pub schema_version: u16,
    pub saved_at_ms: u64,
    pub session_start_ms: u64,
    pub cumulative_perp_cvd: f64,
    pub cumulative_spot_cvd: f64,
    pub cvd_current_interval: Option<u64>,
    pub cvd_completed_perp: f64,
    pub cvd_completed_spot: f64,
}

#[derive(Debug, Clone, Copy)]
pub enum TradeType {
    Perp,
    Spot,
}

#[derive(Debug)]
struct VenueBucket {
    bar: crate::domain::PerpBandBar,
    last_time: u64,
    last_id: String,
}

#[derive(Debug)]
struct PriceBucket {
    candle: Candle,
    first: (u64, u64),
    last: (u64, u64),
}

/// Builds the Binance price candle plus the active cross-venue indicators.
#[derive(Debug)]
pub struct EnhancedCandlestickBuilder {
    prices: BTreeMap<u64, PriceBucket>,
    perp_prices: BTreeMap<u64, [Option<VenueBucket>; crate::domain::Venue::ALL.len()]>,
    pending: BTreeSet<u64>,
    pub feeds: super::trade_state::TradeState,
    clock_ms: u64,
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    interval: Duration,
    session_start: NaiveTime,
    active_session_start_ms: u64,
    open_interest_candles: BTreeMap<u64, OpenInterestOhlc>,
    trade_deltas: BTreeMap<u64, TradeDelta>,
    cumulative_perp_cvd: f64,
    cumulative_spot_cvd: f64,
    cvd_current_interval: Option<u64>,
    cvd_completed_perp: f64,
    cvd_completed_spot: f64,
}

impl EnhancedCandlestickBuilder {
    #[must_use]
    pub fn new(interval_secs: u64) -> Self {
        Self::with_config(interval_secs, &IndicatorConfig::default())
    }

    #[must_use]
    pub fn with_config(interval_secs: u64, config: &IndicatorConfig) -> Self {
        Self {
            prices: BTreeMap::new(),
            perp_prices: BTreeMap::new(),
            pending: BTreeSet::new(),
            feeds: Default::default(),
            clock_ms: 0,
            current_candle: None,
            current_interval_time: None,
            interval: Duration::from_secs(interval_secs),
            session_start: config.weekly_session_start_utc,
            active_session_start_ms: 0,
            open_interest_candles: BTreeMap::new(),
            trade_deltas: BTreeMap::new(),
            cumulative_perp_cvd: 0.0,
            cumulative_spot_cvd: 0.0,
            cvd_current_interval: None,
            cvd_completed_perp: 0.0,
            cvd_completed_spot: 0.0,
        }
    }

    #[must_use]
    pub fn session_start_for(&self, timestamp_ms: u64) -> u64 {
        weekly_session_anchor_ms(timestamp_ms, self.session_start)
    }

    pub fn replay_builder(&self) -> Self {
        Self::with_config(
            self.interval.as_secs(),
            &IndicatorConfig {
                weekly_session_start_utc: self.session_start,
            },
        )
    }

    pub fn restore_recent_open_interest(&mut self, rows: &[TotalData]) {
        for row in rows.iter().rev().take(3) {
            if let Some(ohlc) = row.open_interest_ohlc.filter(|c| c.verified()) {
                self.open_interest_candles
                    .insert(row.candle_open_time_secs, ohlc);
            }
        }
    }

    pub fn seed_enriched_history(&mut self, rows: &[TotalData]) {
        let Some(latest) = rows.last() else {
            return;
        };
        if latest.provenance.open_interest.is_available() {
            if let Some(ohlc) = latest.open_interest_ohlc.filter(|c| c.verified()) {
                self.open_interest_candles
                    .entry(latest.candle_open_time_secs)
                    .or_insert(ohlc);
            }
        }
        if latest.provenance.perp_cvd.is_available() {
            self.cumulative_perp_cvd = latest.cumulative_perp_volume_delta;
        }
        if latest.provenance.spot_cvd.is_available() {
            self.cumulative_spot_cvd = latest.cumulative_spot_volume_delta;
        }
    }

    pub fn update_open_interest(
        &mut self,
        value: f64,
        time_ms: u64,
        coverage_complete: bool,
    ) -> Option<OpenInterestOhlc> {
        if !coverage_complete || !value.is_finite() || value <= 0.0 || time_ms == 0 {
            return None;
        }
        let minute = time_ms / 60_000 * 60;
        if self
            .open_interest_candles
            .last_key_value()
            .is_some_and(|(&last, _)| minute < last)
        {
            return None;
        }
        let candle = self
            .open_interest_candles
            .entry(minute)
            .or_insert_with(|| OpenInterestOhlc::new(value));
        candle.observe(value);
        let result = *candle;
        while self.open_interest_candles.len() > 3 {
            self.open_interest_candles.pop_first();
        }
        Some(result)
    }

    fn ensure_session(&mut self, event_time_ms: u64) -> bool {
        let session = self.session_start_for(event_time_ms);
        if self.active_session_start_ms == 0 {
            self.active_session_start_ms = session;
        } else if session < self.active_session_start_ms {
            return false;
        } else if session > self.active_session_start_ms {
            self.active_session_start_ms = session;
            self.cumulative_perp_cvd = 0.0;
            self.cumulative_spot_cvd = 0.0;
            self.cvd_current_interval = None;
            self.cvd_completed_perp = 0.0;
            self.cvd_completed_spot = 0.0;
            tracing::info!(
                session_start_ms = session,
                "reset weekly aggregate indicators"
            );
        }
        true
    }

    fn record_cvd(
        &mut self,
        price: f64,
        quantity_base: f64,
        is_buy: bool,
        trade_type: TradeType,
        event_time: u64,
        count: u64,
    ) {
        let signed = if is_buy { 1.0 } else { -1.0 } * price * quantity_base;
        let time = event_time / 1_000 / self.interval.as_secs() * self.interval.as_secs();
        let delta = self.trade_deltas.entry(time).or_insert(TradeDelta {
            universe_mask: crate::domain::Venue::TRADE_MASK,
            perp_volume: Some(0.0),
            spot_volume: Some(0.0),
            ..Default::default()
        });
        delta.trade_count = Some(delta.trade_count.unwrap_or(0).saturating_add(count));
        match trade_type {
            TradeType::Perp => {
                delta.perp += signed;
                *delta.perp_volume.as_mut().unwrap() += price * quantity_base;
            }
            TradeType::Spot => {
                delta.spot += signed;
                *delta.spot_volume.as_mut().unwrap() += price * quantity_base;
            }
        }
        if self.session_start_for(event_time) == self.active_session_start_ms {
            match trade_type {
                TradeType::Perp => self.cumulative_perp_cvd += signed,
                TradeType::Spot => self.cumulative_spot_cvd += signed,
            }
        }
        self.pending.insert(time);
    }

    fn advance_cvd_interval(&mut self, event_time_ms: u64) -> bool {
        let interval_start =
            event_time_ms / 1_000 / self.interval.as_secs() * self.interval.as_secs();
        if event_time_ms.saturating_add(super::trade_state::LATENESS_MS) < self.clock_ms {
            return false;
        }
        if self
            .cvd_current_interval
            .is_none_or(|current| current < interval_start)
        {
            self.cvd_completed_perp = self.cumulative_perp_cvd;
            self.cvd_completed_spot = self.cumulative_spot_cvd;
            self.cvd_current_interval = Some(interval_start);
        }
        self.clock_ms = self.clock_ms.max(event_time_ms);
        true
    }

    /// Ingest a validated exchange identity once. Production callers pass receipt time;
    /// late trades update event-time buckets, never the current arrival-time bucket.
    pub fn ingest(&mut self, trade: &crate::domain::NormalizedTrade, now: u64) -> bool {
        if !trade.is_valid() || trade.count == 0 || trade.timestamp_ms > now.saturating_add(5_000) {
            return false;
        }
        self.clock_ms = self.clock_ms.max(now);
        if trade
            .timestamp_ms
            .saturating_add(super::trade_state::LATENESS_MS)
            < self.clock_ms
        {
            self.feeds.gap(
                trade.venue,
                trade.market,
                trade.timestamp_ms,
                trade.timestamp_ms,
            );
            metrics::counter!("live_trade_rejections_total", "reason" => "late").increment(1);
            return false;
        }
        if !self.feeds.accept(trade, now) {
            return false;
        }
        // A successful socket handshake is not subscription confirmation. Start
        // coverage at the first valid identified trade; heartbeats maintain it.
        self.feeds.connected(trade.venue, trade.market, now);
        let kind = if trade.market == crate::domain::MarketKind::Spot {
            TradeType::Spot
        } else {
            TradeType::Perp
        };
        let venue = matches!(kind, TradeType::Perp).then_some(trade.venue);
        self.apply_trade(
            trade.price,
            trade.quantity_base,
            trade.is_buy,
            trade.timestamp_ms,
            kind,
            venue,
            trade.id.as_deref().unwrap_or(""),
            trade.count,
        );
        true
    }

    /// Keep the retained builder and already published minutes consistent after a late gap.
    pub fn take_trade_gaps(&mut self) -> std::collections::BTreeMap<u64, u16> {
        let gaps = self.feeds.take_invalidated();
        for (&time, &mask) in &gaps {
            if let Some(delta) = self.trade_deltas.get_mut(&time) {
                delta.coverage_mask &= !mask;
                delta.complete = false;
                self.pending.insert(time);
            }
        }
        gaps
    }

    /// Finalize only after the lateness budget; publish changes before retiring buckets.
    pub fn drain_updates(&mut self, now: u64) -> Vec<TotalData> {
        self.clock_ms = self.clock_ms.max(now);
        for (&time, delta) in &mut self.trade_deltas {
            if !delta.finalized {
                let end = (time + self.interval.as_secs()) * 1_000;
                let mask = self.feeds.mask(time * 1_000, end);
                let finalized = now >= end + super::trade_state::LATENESS_MS;
                if delta.coverage_mask != mask || delta.finalized != finalized {
                    delta.coverage_mask = mask;
                    delta.finalized = finalized;
                    delta.complete = finalized && mask == crate::domain::Venue::TRADE_MASK;
                    self.pending.insert(time);
                }
            }
        }
        let pending = std::mem::take(&mut self.pending);
        let rows = pending
            .into_iter()
            .filter_map(|time| {
                self.prices
                    .get(&time)
                    .map(|p| self.row(time, p.candle.clone()))
            })
            .collect();
        let cutoff = now
            .saturating_sub(super::trade_state::LATENESS_MS + self.interval.as_millis() as u64)
            / 1_000;
        self.perp_prices.retain(|&t, _| t >= cutoff);
        self.prices.retain(|&t, _| t >= cutoff);
        self.trade_deltas.retain(|&t, _| t >= cutoff);
        self.feeds.prune(now);
        rows
    }

    fn cvd_at_close(&self, interval_start: u64) -> (f64, f64) {
        if self
            .cvd_current_interval
            .is_some_and(|current| current > interval_start)
        {
            (self.cvd_completed_perp, self.cvd_completed_spot)
        } else {
            (self.cumulative_perp_cvd, self.cumulative_spot_cvd)
        }
    }

    pub fn process_supplemental_trade(
        &mut self,
        price: f64,
        quantity: f64,
        buy: bool,
        time: u64,
        kind: TradeType,
    ) -> bool {
        if !valid_trade(price, quantity, time) || !self.advance_cvd_interval(time) {
            return false;
        }
        self.apply_trade(price, quantity, buy, time, kind, None, "", 1);
        true
    }

    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        buy: bool,
        time: u64,
        kind: TradeType,
    ) -> Option<TotalData> {
        let previous = self.current_interval_time;
        self.apply_trade(
            price,
            quantity,
            buy,
            time,
            kind,
            matches!(kind, TradeType::Perp).then_some(crate::domain::Venue::Binance),
            "",
            1,
        );
        previous
            .filter(|&t| Some(t) != self.current_interval_time)
            .and_then(|t| self.prices.get(&t).map(|p| self.row(t, p.candle.clone())))
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_trade(
        &mut self,
        price: f64,
        quantity: f64,
        buy: bool,
        time: u64,
        kind: TradeType,
        perp_venue: Option<crate::domain::Venue>,
        id: &str,
        count: u64,
    ) {
        if !valid_trade(price, quantity, time) || !self.advance_cvd_interval(time) {
            return;
        }
        // A delayed event from the previous weekly session still belongs to its minute.
        if self.session_start_for(time) >= self.active_session_start_ms {
            self.ensure_session(time);
        }
        self.record_cvd(price, quantity, buy, kind, time, count);
        let Some(venue) = perp_venue else {
            return;
        };
        let minute = time / 1_000 / self.interval.as_secs() * self.interval.as_secs();
        let venue_slot = &mut self.perp_prices.entry(minute).or_default()[venue as usize];
        let bucket = venue_slot.get_or_insert_with(|| VenueBucket {
            bar: crate::domain::PerpBandBar {
                high: price,
                low: price,
                close: price,
                volume: 0.0,
            },
            last_time: time,
            last_id: id.to_owned(),
        });
        bucket.bar.high = bucket.bar.high.max(price);
        bucket.bar.low = bucket.bar.low.min(price);
        bucket.bar.volume += price * quantity;
        // Numeric trade identifiers compare by magnitude; UUIDs have fixed width.
        if (time, id.len(), id)
            >= (
                bucket.last_time,
                bucket.last_id.len(),
                bucket.last_id.as_str(),
            )
        {
            bucket.last_time = time;
            bucket.last_id.clear();
            bucket.last_id.push_str(id);
            bucket.bar.close = price;
        }
        if venue != crate::domain::Venue::Binance {
            return;
        }
        let key = (time, id.parse::<u64>().unwrap_or(0));
        self.prices
            .entry(minute)
            .and_modify(|bucket| {
                bucket.candle.high = bucket.candle.high.max(price);
                bucket.candle.low = bucket.candle.low.min(price);
                bucket.candle.volume += price * quantity;
                if key < bucket.first {
                    bucket.first = key;
                    bucket.candle.open = price;
                }
                if key >= bucket.last {
                    bucket.last = key;
                    bucket.candle.close = price;
                }
            })
            .or_insert(PriceBucket {
                first: key,
                last: key,
                candle: Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: price * quantity,
                },
            });
        if self.current_interval_time.is_none_or(|t| minute >= t) {
            self.current_interval_time = Some(minute);
            self.current_candle = Some(self.prices[&minute].candle.clone());
        }
    }

    #[must_use]
    pub fn get_current_candle_data(&self) -> Option<TotalData> {
        Some(self.row(self.current_interval_time?, self.current_candle.clone()?))
    }

    fn row(&self, candle_open_time_secs: u64, candle: Candle) -> TotalData {
        let (perp_cvd, spot_cvd) = self.cvd_at_close(candle_open_time_secs);
        TotalData {
            oi_five_minute: None,
            perp_bands: self.perp_prices.get(&candle_open_time_secs).map(|slots| {
                let delta = self.trade_deltas.get(&candle_open_time_secs);
                let mut minute = crate::domain::PerpBandMinute::default();
                for (i, slot) in slots.iter().enumerate() {
                    minute.venues[i] = slot.as_ref().map(|s| s.bar);
                    if delta.is_some_and(|d| d.finalized && d.coverage_mask & (1 << (i * 2)) != 0) {
                        minute.certified |= 1 << i;
                    }
                }
                Box::new(minute)
            }),
            candle_checked_at_ms: 0,
            revisions: Default::default(),
            candle_open_time_secs,
            current_time_ms: current_unix_time(),
            candle,
            open_interest: self
                .open_interest_candles
                .get(&candle_open_time_secs)
                .map_or(0.0, |candle| candle.close),
            open_interest_ohlc: self
                .open_interest_candles
                .get(&candle_open_time_secs)
                .copied(),
            trade_delta: self.trade_deltas.get(&candle_open_time_secs).copied(),
            cumulative_perp_volume_delta: perp_cvd,
            cumulative_spot_volume_delta: spot_cvd,
            funding: Default::default(),
            provenance: DataProvenance {
                funding: MetricSource::Unavailable,
                candle: MetricSource::LiveStream,
                open_interest: if self
                    .open_interest_candles
                    .contains_key(&candle_open_time_secs)
                {
                    MetricSource::LiveStream
                } else {
                    MetricSource::Unavailable
                },
                perp_cvd: MetricSource::LiveStream,
                spot_cvd: MetricSource::LiveStream,
            },
        }
    }

    #[must_use]
    pub fn indicator_checkpoint(&self, saved_at_ms: u64) -> IndicatorCheckpoint {
        IndicatorCheckpoint {
            schema_version: INDICATOR_CHECKPOINT_SCHEMA_VERSION,
            saved_at_ms,
            session_start_ms: self.active_session_start_ms,
            cumulative_perp_cvd: self.cumulative_perp_cvd,
            cumulative_spot_cvd: self.cumulative_spot_cvd,
            cvd_current_interval: self.cvd_current_interval,
            cvd_completed_perp: self.cvd_completed_perp,
            cvd_completed_spot: self.cvd_completed_spot,
        }
    }

    pub fn restore_indicators(&mut self, checkpoint: &IndicatorCheckpoint, now_ms: u64) -> bool {
        let valid_number = |value: f64| value.is_finite();
        if checkpoint.schema_version != INDICATOR_CHECKPOINT_SCHEMA_VERSION
            || checkpoint.session_start_ms != self.session_start_for(now_ms)
            || checkpoint.saved_at_ms > now_ms
            || !valid_number(checkpoint.cumulative_perp_cvd)
            || !valid_number(checkpoint.cumulative_spot_cvd)
            || !valid_number(checkpoint.cvd_completed_perp)
            || !valid_number(checkpoint.cvd_completed_spot)
        {
            return false;
        }
        self.active_session_start_ms = checkpoint.session_start_ms;
        self.cumulative_perp_cvd = checkpoint.cumulative_perp_cvd;
        self.cumulative_spot_cvd = checkpoint.cumulative_spot_cvd;
        self.cvd_current_interval = checkpoint.cvd_current_interval;
        self.cvd_completed_perp = checkpoint.cvd_completed_perp;
        self.cvd_completed_spot = checkpoint.cvd_completed_spot;
        true
    }
}

fn valid_trade(price: f64, quantity_base: f64, timestamp_ms: u64) -> bool {
    price.is_finite()
        && quantity_base.is_finite()
        && price > 0.0
        && quantity_base > 0.0
        && timestamp_ms > 0
}

fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tape_counts_primary_and_secondary_markets_once_in_their_minute() {
        let start = 1_704_121_200_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        builder.process_trade(100.0, 1.0, true, start, TradeType::Perp);
        builder.process_trade(100.0, 2.0, false, start + 1, TradeType::Spot);
        builder.process_supplemental_trade(100.0, 3.0, true, start + 2, TradeType::Perp);
        builder.process_supplemental_trade(100.0, 4.0, false, start + 3, TradeType::Spot);
        builder.process_trade(f64::NAN, 1.0, true, start + 4, TradeType::Perp);
        for _ in 0..2 {
            assert_eq!(
                builder
                    .get_current_candle_data()
                    .unwrap()
                    .trade_delta
                    .unwrap()
                    .trade_count,
                Some(4)
            );
        }
        let closed = builder
            .process_trade(100.0, 1.0, true, start + 60_000, TradeType::Perp)
            .unwrap();
        assert_eq!(closed.trade_delta.unwrap().trade_count, Some(4));
        assert_eq!(closed.trade_delta.unwrap().perp_volume, Some(400.0));
        assert_eq!(closed.trade_delta.unwrap().spot_volume, Some(600.0));
        assert_eq!(closed.trade_delta.unwrap().perp, 400.0);
        assert_eq!(closed.trade_delta.unwrap().spot, -600.0);
        let next = builder
            .get_current_candle_data()
            .unwrap()
            .trade_delta
            .unwrap();
        assert_eq!(next.perp_volume, Some(100.0));
        assert_eq!(next.spot_volume, Some(0.0));
        assert_eq!(
            builder
                .get_current_candle_data()
                .unwrap()
                .trade_delta
                .unwrap()
                .trade_count,
            Some(1)
        );
    }

    #[test]
    fn open_interest_candles_preserve_extremes_and_minute_boundaries() {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        for value in [100.0, 120.0, 90.0, 110.0] {
            builder.update_open_interest(value, 120_000, true).unwrap();
        }
        let first = builder.open_interest_candles[&120];
        assert_eq!(
            first,
            OpenInterestOhlc {
                venue_mask: crate::domain::Venue::PERP_MASK,
                coverage_complete: true,
                open: 100.0,
                high: 120.0,
                low: 90.0,
                close: 110.0
            }
        );
        let next = builder.update_open_interest(150.0, 180_000, true).unwrap();
        assert_eq!(next, OpenInterestOhlc::new(150.0));
        assert_eq!(builder.open_interest_candles[&120], first);
        assert!(builder
            .update_open_interest(f64::NAN, 180_000, true)
            .is_none());
        assert!(builder.update_open_interest(500.0, 120_000, true).is_none());
        let mut row = builder.row(120, Candle::default());
        assert_eq!(row.open_interest, 110.0);
        assert_eq!(row.open_interest_ohlc, Some(first));
        row.provenance.open_interest = MetricSource::LiveStream;
        let encoded = serde_json::to_string(&row).unwrap();
        let decoded: TotalData = serde_json::from_str(&encoded).unwrap();
        let mut restored = EnhancedCandlestickBuilder::new(60);
        restored.seed_enriched_history(&[decoded]);
        let updated = restored.update_open_interest(105.0, 120_001, true).unwrap();
        assert_eq!(updated.open, 100.0);
        assert_eq!(updated.high, 120.0);
        assert_eq!(updated.low, 90.0);
        assert_eq!(updated.close, 105.0);
    }

    #[test]
    fn secondary_trades_update_cvd_without_repricing_primary_candle() {
        let start = 1_704_121_200_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let _ = builder.process_trade(100.0, 1.0, true, start, TradeType::Perp);
        assert!(builder.process_supplemental_trade(
            200.0,
            1.0,
            false,
            start + 1_000,
            TradeType::Perp,
        ));
        let current = builder.get_current_candle_data().unwrap();
        assert_eq!(current.candle.close, 100.0);
        assert_eq!(current.cumulative_perp_volume_delta, -100.0);
    }

    #[test]
    fn finalized_cvd_excludes_the_first_trade_of_the_next_minute() {
        let start = 1_704_121_200_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        assert!(builder
            .process_trade(100.0, 1.0, true, start, TradeType::Perp)
            .is_none());
        let finalized = builder
            .process_trade(200.0, 1.0, true, start + 60_000, TradeType::Perp)
            .unwrap();
        assert_eq!(finalized.cumulative_perp_volume_delta, 100.0);
        assert_eq!(
            builder
                .get_current_candle_data()
                .unwrap()
                .cumulative_perp_volume_delta,
            300.0
        );
    }

    #[test]
    fn rejects_checkpoints_from_the_previous_exchange_universe() {
        let now = 1_704_121_200_000;
        let mut source = EnhancedCandlestickBuilder::new(60);
        let _ = source.process_supplemental_trade(100.0, 2.0, true, now, TradeType::Spot);
        let mut checkpoint = source.indicator_checkpoint(now + 1);
        checkpoint.schema_version = 2;
        let mut restored = EnhancedCandlestickBuilder::new(60);
        assert!(!restored.restore_indicators(&checkpoint, now + 2));
        assert_eq!(
            restored.indicator_checkpoint(now + 3).cumulative_spot_cvd,
            0.0
        );
    }

    #[test]
    fn checkpoint_restores_cvd() {
        let now = 1_704_121_200_000;
        let config = IndicatorConfig::default();
        let mut source = EnhancedCandlestickBuilder::with_config(60, &config);
        let _ = source.process_supplemental_trade(100.0, 2.0, true, now, TradeType::Spot);
        let mut legacy = serde_json::to_value(source.indicator_checkpoint(now + 1_000)).unwrap();
        legacy["historical_band_prefix"] = serde_json::json!([1.0, 100.0, 10_000.0]);
        legacy["band_current_interval"] = serde_json::json!(now / 1_000);
        legacy["band_current_weight"] = serde_json::json!(1.0);
        let checkpoint: IndicatorCheckpoint = serde_json::from_value(legacy).unwrap();
        assert!(serde_json::to_value(&checkpoint)
            .unwrap()
            .get("band_current_weight")
            .is_none());

        let mut restored = EnhancedCandlestickBuilder::with_config(60, &config);
        assert!(restored.restore_indicators(&checkpoint, now + 2_000));
        assert_eq!(
            restored
                .indicator_checkpoint(now + 3_000)
                .cumulative_spot_cvd,
            200.0
        );
    }

    #[test]
    fn candle_deltas_keep_quote_units_and_survive_the_weekly_anchor() {
        let after = 1_704_115_800_000;
        let before = after - 30_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let _ = builder.process_trade(100.0, 2.0, true, before, TradeType::Perp);
        let _ = builder.process_supplemental_trade(50.0, 1.0, false, before + 1, TradeType::Perp);
        let _ = builder.process_supplemental_trade(100.0, 0.5, true, before + 2, TradeType::Spot);
        let first = builder
            .get_current_candle_data()
            .unwrap()
            .trade_delta
            .unwrap();
        assert_eq!(first.perp, 150.0);
        assert_eq!(first.spot, 50.0);
        assert!(!first.complete);
        // A secondary trade can advance the interval before the price candle closes.
        let _ = builder.process_supplemental_trade(100.0, 3.0, false, after, TradeType::Spot);
        let closed = builder
            .process_trade(100.0, 1.0, true, after + 1, TradeType::Perp)
            .unwrap();
        assert_eq!(closed.trade_delta.unwrap().perp, 150.0);
        assert_eq!(closed.trade_delta.unwrap().spot, 50.0);
        let current = builder
            .get_current_candle_data()
            .unwrap()
            .trade_delta
            .unwrap();
        assert_eq!(current.perp, 100.0);
        assert_eq!(current.spot, -300.0);
        assert!(!current.complete); // Adjacent buckets alone do not prove feed coverage.
                                    // Snapshots replace the contribution; reading twice never increments it.
        assert_eq!(
            builder
                .get_current_candle_data()
                .unwrap()
                .trade_delta
                .unwrap()
                .perp,
            100.0
        );
        let _ = builder.process_trade(100.0, 1.0, true, after + 180_000, TradeType::Perp);
        assert!(
            !builder
                .get_current_candle_data()
                .unwrap()
                .trade_delta
                .unwrap()
                .complete
        );
    }

    #[test]
    fn session_boundary_resets_both_cvd_legs() {
        let before = 1_704_115_799_000;
        let after = 1_704_115_800_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let _ = builder.process_supplemental_trade(100.0, 1.0, true, before, TradeType::Perp);
        let _ = builder.process_supplemental_trade(100.0, 1.0, true, before, TradeType::Spot);
        let _ = builder.process_supplemental_trade(100.0, 2.0, false, after, TradeType::Spot);
        let checkpoint = builder.indicator_checkpoint(after + 1);
        assert_eq!(checkpoint.cumulative_perp_cvd, 0.0);
        assert_eq!(checkpoint.cumulative_spot_cvd, -200.0);
    }
}
