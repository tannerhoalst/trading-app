use crate::domain::{
    BandMoment, Candle, DataProvenance, DeviationBand, MetricSource, OpenInterestOhlc, TotalData,
    TradeDelta,
};
use chrono::{DateTime, Datelike, Days, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};

pub const INDICATOR_CHECKPOINT_SCHEMA_VERSION: u16 = 4;

#[derive(Debug, Clone)]
pub struct IndicatorConfig {
    pub weekly_session_start_utc: NaiveTime,
    pub deviation_band_multiplier: f64,
    pub aggregate_deviation_bands: bool,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        Self {
            weekly_session_start_utc: NaiveTime::from_hms_opt(13, 30, 0).unwrap_or_default(),
            deviation_band_multiplier: 2.5,
            aggregate_deviation_bands: false,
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
    #[serde(default)]
    pub historical_band_prefix: [f64; 3],
    pub schema_version: u16,
    pub saved_at_ms: u64,
    pub session_start_ms: u64,
    pub cumulative_perp_cvd: f64,
    pub cumulative_spot_cvd: f64,
    pub cvd_current_interval: Option<u64>,
    pub cvd_completed_perp: f64,
    pub cvd_completed_spot: f64,
    pub band_current_interval: Option<u64>,
    pub band_completed_weight: f64,
    pub band_completed_weighted_price: f64,
    pub band_completed_weighted_squared: f64,
    pub band_current_weight: f64,
    pub band_current_weighted_price: f64,
    pub band_current_weighted_squared: f64,
}

#[derive(Debug, Clone, Copy)]
pub enum TradeType {
    Perp,
    Spot,
}

/// Builds the Binance price candle plus the active cross-venue indicators.
#[derive(Debug)]
pub struct EnhancedCandlestickBuilder {
    historical_band_prefix: [f64; 3],
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    previous_candles: Vec<Candle>,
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
    last_computed_bands: DeviationBand,
    deviation_band_multiplier: f64,
    aggregate_deviation_bands: bool,
    band_moments: BTreeMap<u64, BandMoment>,
    band_current_interval: Option<u64>,
    band_completed_weight: f64,
    band_completed_weighted_price: f64,
    band_completed_weighted_squared: f64,
    band_current_weight: f64,
    band_current_weighted_price: f64,
    band_current_weighted_squared: f64,
}

impl EnhancedCandlestickBuilder {
    #[must_use]
    pub fn new(interval_secs: u64) -> Self {
        Self::with_config(interval_secs, &IndicatorConfig::default())
    }

    #[must_use]
    pub fn with_config(interval_secs: u64, config: &IndicatorConfig) -> Self {
        Self {
            historical_band_prefix: [0.0; 3],
            current_candle: None,
            current_interval_time: None,
            previous_candles: Vec::with_capacity(1_440),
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
            last_computed_bands: DeviationBand::default(),
            deviation_band_multiplier: config.deviation_band_multiplier,
            aggregate_deviation_bands: config.aggregate_deviation_bands,
            band_moments: BTreeMap::new(),
            band_current_interval: None,
            band_completed_weight: 0.0,
            band_completed_weighted_price: 0.0,
            band_completed_weighted_squared: 0.0,
            band_current_weight: 0.0,
            band_current_weighted_price: 0.0,
            band_current_weighted_squared: 0.0,
        }
    }

    #[must_use]
    pub fn session_start_for(&self, timestamp_ms: u64) -> u64 {
        weekly_session_anchor_ms(timestamp_ms, self.session_start)
    }

    pub fn seed_price_history(&mut self, candles: &[Candle]) {
        self.previous_candles = candles.iter().rev().take(1_440).cloned().collect();
        self.previous_candles.reverse();
    }

    pub fn seed_enriched_history(&mut self, rows: &[TotalData]) {
        let Some(latest) = rows.last() else {
            return;
        };
        let candles = rows
            .iter()
            .map(|row| row.candle.clone())
            .collect::<Vec<_>>();
        self.seed_price_history(&candles);
        if latest.provenance.open_interest.is_available() {
            if let Some(ohlc) = latest
                .open_interest_ohlc
                .filter(|candle| candle.coverage_complete)
            {
                self.open_interest_candles
                    .entry(latest.candle_open_time)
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
            self.reset_band_state();
            tracing::info!(
                session_start_ms = session,
                "reset weekly aggregate indicators"
            );
        }
        true
    }

    fn record_cvd(&mut self, price: f64, quantity_base: f64, is_buy: bool, trade_type: TradeType) {
        let signed_notional = if is_buy { 1.0 } else { -1.0 } * price * quantity_base;
        // Independent of the legacy weekly cumulative counters, including at the anchor.
        if let Some(time) = self.cvd_current_interval {
            let complete = self
                .trade_deltas
                .last_key_value()
                .is_some_and(|(&last, _)| time == last || time == last + self.interval.as_secs());
            let delta = self.trade_deltas.entry(time).or_insert(TradeDelta {
                complete,
                perp_volume: Some(0.0),
                spot_volume: Some(0.0),
                ..TradeDelta::default()
            });
            delta.trade_count = Some(delta.trade_count.unwrap_or(0).saturating_add(1));
            match trade_type {
                TradeType::Perp => {
                    delta.perp += signed_notional;
                    *delta.perp_volume.get_or_insert(0.0) += price * quantity_base;
                }
                TradeType::Spot => {
                    delta.spot += signed_notional;
                    *delta.spot_volume.get_or_insert(0.0) += price * quantity_base;
                }
            }
            while self.trade_deltas.len() > 3 {
                self.trade_deltas.pop_first();
            }
        }
        match trade_type {
            TradeType::Perp => self.cumulative_perp_cvd += signed_notional,
            TradeType::Spot => self.cumulative_spot_cvd += signed_notional,
        }
    }

    fn advance_cvd_interval(&mut self, event_time_ms: u64) -> bool {
        let timestamp = event_time_ms / 1_000;
        let interval_start = timestamp - timestamp % self.interval.as_secs();
        match self.cvd_current_interval {
            None => self.cvd_current_interval = Some(interval_start),
            Some(current) if current == interval_start => {}
            Some(current) if current < interval_start => {
                self.cvd_completed_perp = self.cumulative_perp_cvd;
                self.cvd_completed_spot = self.cumulative_spot_cvd;
                self.cvd_current_interval = Some(interval_start);
            }
            Some(_) => return false,
        }
        true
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

    /// Record a trade from a secondary venue without allowing it to re-price the Binance candle.
    pub fn process_supplemental_trade(
        &mut self,
        price: f64,
        quantity_base: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
    ) -> bool {
        if !valid_trade(price, quantity_base, trade_time_ms)
            || !self.ensure_session(trade_time_ms)
            || !self.advance_cvd_interval(trade_time_ms)
        {
            return false;
        }
        self.record_cvd(price, quantity_base, is_buy, trade_type);
        true
    }

    /// Replace this minute's OI-weighted price moments; commit once when the next minute starts.
    pub fn process_aggregate_deviation_sample(
        &mut self,
        price: f64,
        price_second_moment: f64,
        open_interest_base: f64,
        sample_time_ms: u64,
    ) -> bool {
        if !self.aggregate_deviation_bands
            || !valid_trade(price, open_interest_base, sample_time_ms)
            || !price_second_moment.is_finite()
            || price_second_moment < price * price * (1.0 - 1e-12)
            || !(price_second_moment * open_interest_base).is_finite()
            || !self.ensure_session(sample_time_ms)
        {
            return false;
        }
        let timestamp = sample_time_ms / 1_000;
        let interval_start = timestamp - timestamp % self.interval.as_secs();
        match self.band_current_interval {
            None => self.band_current_interval = Some(interval_start),
            Some(current) if current == interval_start => {}
            Some(current) if current < interval_start => {
                self.band_completed_weight += self.band_current_weight;
                self.band_completed_weighted_price += self.band_current_weighted_price;
                self.band_completed_weighted_squared += self.band_current_weighted_squared;
                self.band_current_weight = 0.0;
                self.band_current_weighted_price = 0.0;
                self.band_current_weighted_squared = 0.0;
                self.band_current_interval = Some(interval_start);
                self.recalculate_bands();
            }
            Some(_) => return false,
        }
        self.band_current_weight = open_interest_base;
        self.band_current_weighted_price = price * open_interest_base;
        self.band_current_weighted_squared = price_second_moment * open_interest_base;
        self.band_moments.insert(
            interval_start,
            BandMoment {
                weight: self.band_current_weight,
                weighted_price: self.band_current_weighted_price,
                weighted_squared: self.band_current_weighted_squared,
                multiplier: self.deviation_band_multiplier,
            },
        );
        // Keep the just-finalized candle available even when samples advance before price trades.
        while self.band_moments.len() > 3 {
            self.band_moments.pop_first();
        }
        true
    }

    /// Process a primary Binance trade. Spot trades update CVD only; perpetual trades own OHLC.
    pub fn process_trade(
        &mut self,
        price: f64,
        quantity_base: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
    ) -> Option<TotalData> {
        if !valid_trade(price, quantity_base, trade_time_ms)
            || !self.ensure_session(trade_time_ms)
            || !self.advance_cvd_interval(trade_time_ms)
        {
            return None;
        }
        self.record_cvd(price, quantity_base, is_buy, trade_type);
        if matches!(trade_type, TradeType::Spot) {
            return None;
        }

        let timestamp = trade_time_ms / 1_000;
        let interval_start = timestamp - timestamp % self.interval.as_secs();
        match self.current_interval_time {
            Some(current) if current == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    candle.high = candle.high.max(price);
                    candle.low = candle.low.min(price);
                    candle.close = price;
                    candle.volume += price * quantity_base;
                }
                None
            }
            Some(current) if current < interval_start => {
                let finalized = self.current_candle.take()?;
                self.previous_candles.push(finalized.clone());
                if self.previous_candles.len() > 1_440 {
                    self.previous_candles.remove(0);
                }
                let row = self.row(current, finalized);
                self.start_candle(interval_start, price, quantity_base);
                Some(row)
            }
            Some(_) => None,
            None => {
                self.start_candle(interval_start, price, quantity_base);
                None
            }
        }
    }

    #[must_use]
    pub fn get_current_candle_data(&self) -> Option<TotalData> {
        Some(self.row(self.current_interval_time?, self.current_candle.clone()?))
    }

    fn start_candle(&mut self, interval_start: u64, price: f64, quantity_base: f64) {
        self.current_interval_time = Some(interval_start);
        self.current_candle = Some(Candle {
            open: price,
            high: price,
            low: price,
            close: price,
            volume: price * quantity_base,
        });
    }

    fn row(&self, candle_open_time: u64, candle: Candle) -> TotalData {
        let (perp_cvd, spot_cvd) = self.cvd_at_close(candle_open_time);
        TotalData {
            candle_open_time,
            current_time: current_unix_time(),
            candle,
            bands: self.last_computed_bands.clone(),
            band_moment: self.band_moments.get(&candle_open_time).copied(),
            open_interest: self
                .open_interest_candles
                .get(&candle_open_time)
                .map_or(0.0, |candle| candle.close),
            open_interest_ohlc: self.open_interest_candles.get(&candle_open_time).copied(),
            trade_delta: self.trade_deltas.get(&candle_open_time).copied(),
            cumulative_perp_volume_delta: perp_cvd,
            cumulative_spot_volume_delta: spot_cvd,
            derivatives: Default::default(),
            provenance: DataProvenance {
                candle: MetricSource::LiveStream,
                bands: if self.band_completed_weight > 0.0 {
                    MetricSource::LiveStream
                } else {
                    MetricSource::Unavailable
                },
                open_interest: if self.open_interest_candles.contains_key(&candle_open_time) {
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
            historical_band_prefix: self.historical_band_prefix,
            schema_version: INDICATOR_CHECKPOINT_SCHEMA_VERSION,
            saved_at_ms,
            session_start_ms: self.active_session_start_ms,
            cumulative_perp_cvd: self.cumulative_perp_cvd,
            cumulative_spot_cvd: self.cumulative_spot_cvd,
            cvd_current_interval: self.cvd_current_interval,
            cvd_completed_perp: self.cvd_completed_perp,
            cvd_completed_spot: self.cvd_completed_spot,
            band_current_interval: self.band_current_interval,
            band_completed_weight: self.band_completed_weight,
            band_completed_weighted_price: self.band_completed_weighted_price,
            band_completed_weighted_squared: self.band_completed_weighted_squared,
            band_current_weight: self.band_current_weight,
            band_current_weighted_price: self.band_current_weighted_price,
            band_current_weighted_squared: self.band_current_weighted_squared,
        }
    }

    pub fn restore_indicators(&mut self, checkpoint: &IndicatorCheckpoint, now_ms: u64) -> bool {
        if checkpoint
            .historical_band_prefix
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return false;
        }
        let valid_number = |value: f64| value.is_finite();
        if checkpoint.schema_version != INDICATOR_CHECKPOINT_SCHEMA_VERSION
            || checkpoint.session_start_ms != self.session_start_for(now_ms)
            || checkpoint.saved_at_ms > now_ms
            || !valid_number(checkpoint.cumulative_perp_cvd)
            || !valid_number(checkpoint.cumulative_spot_cvd)
            || !valid_number(checkpoint.cvd_completed_perp)
            || !valid_number(checkpoint.cvd_completed_spot)
            || !valid_number(checkpoint.band_completed_weight)
            || !valid_number(checkpoint.band_completed_weighted_price)
            || !valid_number(checkpoint.band_completed_weighted_squared)
            || !valid_number(checkpoint.band_current_weight)
            || !valid_number(checkpoint.band_current_weighted_price)
            || !valid_number(checkpoint.band_current_weighted_squared)
            || checkpoint.band_completed_weight < 0.0
            || checkpoint.band_current_weight < 0.0
        {
            return false;
        }
        self.active_session_start_ms = checkpoint.session_start_ms;
        self.historical_band_prefix = checkpoint.historical_band_prefix;
        self.cumulative_perp_cvd = checkpoint.cumulative_perp_cvd;
        self.cumulative_spot_cvd = checkpoint.cumulative_spot_cvd;
        self.cvd_current_interval = checkpoint.cvd_current_interval;
        self.cvd_completed_perp = checkpoint.cvd_completed_perp;
        self.cvd_completed_spot = checkpoint.cvd_completed_spot;
        self.band_current_interval = checkpoint.band_current_interval;
        self.band_completed_weight = checkpoint.band_completed_weight;
        self.band_completed_weighted_price = checkpoint.band_completed_weighted_price;
        self.band_completed_weighted_squared = checkpoint.band_completed_weighted_squared;
        self.band_current_weight = checkpoint.band_current_weight;
        self.band_current_weighted_price = checkpoint.band_current_weighted_price;
        self.band_current_weighted_squared = checkpoint.band_current_weighted_squared;
        if let Some(time) = self
            .band_current_interval
            .filter(|_| self.band_current_weight > 0.0)
        {
            self.band_moments.insert(
                time,
                BandMoment {
                    weight: self.band_current_weight,
                    weighted_price: self.band_current_weighted_price,
                    weighted_squared: self.band_current_weighted_squared,
                    multiplier: self.deviation_band_multiplier,
                },
            );
        }
        self.recalculate_bands();
        true
    }

    fn reset_band_state(&mut self) {
        self.historical_band_prefix = [0.0; 3];
        self.band_current_interval = None;
        self.band_completed_weight = 0.0;
        self.band_completed_weighted_price = 0.0;
        self.band_completed_weighted_squared = 0.0;
        self.band_current_weight = 0.0;
        self.band_current_weighted_price = 0.0;
        self.band_current_weighted_squared = 0.0;
        self.last_computed_bands = DeviationBand::default();
    }

    pub(crate) fn historical_band_settings(&self) -> (NaiveTime, f64) {
        (self.session_start, self.deviation_band_multiplier)
    }

    /// Replace the archive-only contribution, retaining local completed/current moments.
    /// Persisting this prefix separately makes refreshes and process restarts idempotent.
    pub(crate) fn replace_historical_band_prefix(
        &mut self,
        moments: &[crate::domain::HistoricalMoment],
        now_ms: u64,
    ) {
        if !self.ensure_session(now_ms) {
            return;
        }
        let mut prefix = [0.0; 3];
        for moment in moments
            .iter()
            .filter(|m| m.time >= self.active_session_start_ms && m.time + 60_000 <= now_ms)
        {
            prefix[0] += moment.weight;
            prefix[1] += moment.weighted_price;
            prefix[2] += moment.weighted_squared;
        }
        self.band_completed_weight =
            (self.band_completed_weight - self.historical_band_prefix[0]).max(0.0) + prefix[0];
        self.band_completed_weighted_price =
            (self.band_completed_weighted_price - self.historical_band_prefix[1]).max(0.0)
                + prefix[1];
        self.band_completed_weighted_squared =
            (self.band_completed_weighted_squared - self.historical_band_prefix[2]).max(0.0)
                + prefix[2];
        self.historical_band_prefix = prefix;
        self.recalculate_bands();
    }

    fn recalculate_bands(&mut self) {
        self.last_computed_bands = super::bands::from_moments(
            self.band_completed_weight,
            self.band_completed_weighted_price,
            self.band_completed_weighted_squared,
            self.deviation_band_multiplier,
        );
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
    fn aggregate_bands_use_closing_oi_moments_once_per_minute() {
        let start = 1_704_121_200_000;
        let config = IndicatorConfig {
            aggregate_deviation_bands: true,
            ..IndicatorConfig::default()
        };
        let mut builder = EnhancedCandlestickBuilder::with_config(60, &config);
        assert!(builder.process_aggregate_deviation_sample(100.0, 10_000.0, 999.0, start));
        // Final minute snapshot: prices 100 and 200 with equal OI. Earlier snapshots are replaced.
        assert!(builder.process_aggregate_deviation_sample(150.0, 25_000.0, 2.0, start + 1_000));
        let _ = builder.process_trade(150.0, 1.0, true, start, TradeType::Perp);
        assert!(builder.process_aggregate_deviation_sample(150.0, 22_500.0, 1.0, start + 60_000));
        let finalized = builder
            .process_trade(151.0, 1.0, true, start + 60_000, TradeType::Perp)
            .unwrap();
        assert!((finalized.bands.vwap - 150.0).abs() < 1e-9);
        assert!((finalized.bands.std - 50.0).abs() < 1e-9);
        assert_eq!(
            finalized.band_moment,
            Some(BandMoment {
                weight: 2.0,
                weighted_price: 300.0,
                weighted_squared: 50_000.0,
                multiplier: 2.5,
            })
        );
        assert_eq!(
            builder
                .get_current_candle_data()
                .unwrap()
                .band_moment
                .unwrap()
                .weight,
            1.0
        );
        // Older JSON rows remain readable without inventing per-minute moments.
        let mut legacy = serde_json::to_value(&finalized).unwrap();
        legacy.as_object_mut().unwrap().remove("band_moment");
        assert!(serde_json::from_value::<TotalData>(legacy)
            .unwrap()
            .band_moment
            .is_none());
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
    fn checkpoint_restores_cvd_and_band_moments() {
        let now = 1_704_121_200_000;
        let config = IndicatorConfig {
            aggregate_deviation_bands: true,
            ..IndicatorConfig::default()
        };
        let mut source = EnhancedCandlestickBuilder::with_config(60, &config);
        let _ = source.process_supplemental_trade(100.0, 2.0, true, now, TradeType::Spot);
        let _ = source.process_aggregate_deviation_sample(100.0, 10_000.0, 1.0, now);
        let checkpoint = source.indicator_checkpoint(now + 1_000);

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
        assert!(current.complete);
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
