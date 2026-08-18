use crate::math::spot_pressure::{SpotPressureCalculator, SpotPressureSnapshot};
use crate::math::types::{
    BookBalance, Candle, DataProvenance, DeviationBand, HistoricalMinute, HistoricalOpenInterest,
    HistoricalUsdPremium, LiquidationDelta, MetricSource, PerpImbalance, TapeSpeed, TotalData,
    UsdPremium,
};
use chrono::{DateTime, Datelike, Days, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

const FLOW_CHECKPOINT_SCHEMA_VERSION: u16 = 2;
const DEFAULT_FLOW_IMBALANCE_BAR_MINUTES: usize = 5;
const DEFAULT_FLOW_IMBALANCE_LOOKBACK_BARS: usize = 1_440;
const DEFAULT_FLOW_IMBALANCE_FAST_BARS: usize = 36;
const MIN_FLOW_BASELINE_SAMPLES: usize = 288;
const REVERSAL_VELOCITY_LAG_BARS: usize = 3;
const EXTREMITY_WEIGHT: f64 = 0.40;
const OPPOSITION_WEIGHT: f64 = 0.25;
const REVERSAL_WEIGHT: f64 = 0.25;
const ACTIVITY_WEIGHT: f64 = 0.10;

#[derive(Debug, Clone)]
pub struct IndicatorConfig {
    pub volatility_window: usize,
    pub spot_pressure_constant: f64,
    pub weekly_session_start_utc: NaiveTime,
    pub deviation_band_multiplier: f64,
    pub flow_imbalance_bar_minutes: usize,
    pub flow_imbalance_lookback_bars: usize,
    pub flow_imbalance_fast_bars: usize,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        Self {
            volatility_window: 100,
            spot_pressure_constant: 1.0,
            weekly_session_start_utc: NaiveTime::from_hms_opt(13, 30, 0).unwrap_or_default(),
            deviation_band_multiplier: 2.5,
            flow_imbalance_bar_minutes: DEFAULT_FLOW_IMBALANCE_BAR_MINUTES,
            flow_imbalance_lookback_bars: DEFAULT_FLOW_IMBALANCE_LOOKBACK_BARS,
            flow_imbalance_fast_bars: DEFAULT_FLOW_IMBALANCE_FAST_BARS,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FlowSample {
    open_time: u64,
    perp_delta: f64,
    spot_delta: f64,
    perp_quote_volume: f64,
    spot_quote_volume: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct FlowBar {
    open_time: u64,
    perp_delta: f64,
    spot_delta: f64,
    perp_quote_volume: f64,
    spot_quote_volume: f64,
}

impl FlowBar {
    fn add(&mut self, sample: FlowSample) {
        self.perp_delta += sample.perp_delta;
        self.spot_delta += sample.spot_delta;
        self.perp_quote_volume += sample.perp_quote_volume;
        self.spot_quote_volume += sample.spot_quote_volume;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FlowContribution {
    open_time: u64,
    increment: f64,
    opposition_quality: f64,
    activity_quality: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct FlowImbalanceSnapshot {
    raw: f64,
    relative: f64,
}

/// Continuous perp/spot reversal confidence against a causal five-day baseline.
///
/// Each closed bar's signed flow is divided by that venue's trailing median activity. The two
/// normalized legs are differenced, continuously weighted by genuine opposing pressure, and
/// accumulated over the fast window. A causal 5th/50th/95th-percentile transform positions that
/// fast state against the long baseline. Extremity, rolling opposition quality, rolling activity,
/// and multi-bar reversal velocity form the public signed confidence spectrum in [-1, 1].
#[derive(Debug, Clone)]
struct FlowImbalanceWindow {
    bar_seconds: u64,
    baseline_seconds: u64,
    fast_window_seconds: u64,
    current_bar: Option<FlowBar>,
    activity_bars: VecDeque<FlowBar>,
    increments: VecDeque<FlowContribution>,
    relative_history: VecDeque<(u64, f64)>,
    fast_flow: f64,
    confidence_score: f64,
}

impl FlowImbalanceWindow {
    fn new(bar_minutes: usize, fast_bars: usize, lookback_bars: usize) -> Self {
        let bar_seconds = (bar_minutes.max(1) as u64).saturating_mul(60);
        Self {
            bar_seconds,
            baseline_seconds: bar_seconds.saturating_mul(lookback_bars.max(1) as u64),
            fast_window_seconds: bar_seconds.saturating_mul(fast_bars.max(1) as u64),
            current_bar: None,
            activity_bars: VecDeque::with_capacity(lookback_bars.max(1)),
            increments: VecDeque::with_capacity(fast_bars.max(1)),
            relative_history: VecDeque::with_capacity(lookback_bars.max(1)),
            fast_flow: 0.0,
            confidence_score: 0.0,
        }
    }

    fn clear(&mut self) {
        self.current_bar = None;
        self.activity_bars.clear();
        self.increments.clear();
        self.relative_history.clear();
        self.fast_flow = 0.0;
        self.confidence_score = 0.0;
    }

    fn advance_to(&mut self, open_time: u64) {
        let next_bar_open = open_time - (open_time % self.bar_seconds);
        if self
            .current_bar
            .is_some_and(|bar| bar.open_time < next_bar_open)
        {
            self.finalize_current_bar();
        }
        self.expire_before(next_bar_open);
    }

    fn push(&mut self, sample: FlowSample) {
        self.advance_to(sample.open_time);
        let bar_open = sample.open_time - (sample.open_time % self.bar_seconds);
        let bar = self.current_bar.get_or_insert(FlowBar {
            open_time: bar_open,
            ..FlowBar::default()
        });
        if bar.open_time != bar_open {
            return;
        }
        bar.add(sample);

        if sample.open_time.saturating_add(60) >= bar_open.saturating_add(self.bar_seconds) {
            self.finalize_current_bar();
        }
    }

    fn snapshot(&self) -> FlowImbalanceSnapshot {
        FlowImbalanceSnapshot {
            raw: self.fast_flow,
            relative: self.confidence_score,
        }
    }

    fn finalize_current_bar(&mut self) {
        let Some(bar) = self.current_bar.take() else {
            return;
        };
        self.expire_before(bar.open_time);
        if bar.perp_quote_volume <= 0.0 || bar.spot_quote_volume <= 0.0 {
            self.confidence_score = 0.0;
            return;
        }

        let perp_scale = Self::median_activity(&self.activity_bars, true)
            .unwrap_or(bar.perp_quote_volume)
            .max(f64::EPSILON);
        let spot_scale = Self::median_activity(&self.activity_bars, false)
            .unwrap_or(bar.spot_quote_volume)
            .max(f64::EPSILON);
        let contribution = Self::normalized_contribution(bar, perp_scale, spot_scale);

        self.activity_bars.push_back(bar);
        self.increments.push_back(contribution);
        self.fast_flow += contribution.increment;
        self.expire_before(bar.open_time);
        self.confidence_score = self.continuous_confidence(self.fast_flow);
        self.relative_history
            .push_back((bar.open_time, self.fast_flow));
    }

    fn normalized_contribution(bar: FlowBar, perp_scale: f64, spot_scale: f64) -> FlowContribution {
        if bar.perp_quote_volume <= 0.0
            || bar.spot_quote_volume <= 0.0
            || perp_scale <= 0.0
            || spot_scale <= 0.0
        {
            return FlowContribution {
                open_time: bar.open_time,
                ..FlowContribution::default()
            };
        }
        let perp_pressure = bar.perp_delta / bar.perp_quote_volume;
        let spot_pressure = bar.spot_delta / bar.spot_quote_volume;
        let pressure_energy = perp_pressure.powi(2) + spot_pressure.powi(2);
        let opposition = if pressure_energy > f64::EPSILON {
            (-2.0 * perp_pressure * spot_pressure / pressure_energy).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let activity_ratio = (bar.perp_quote_volume / perp_scale)
            .min(bar.spot_quote_volume / spot_scale)
            .clamp(0.0, 1.0);
        FlowContribution {
            open_time: bar.open_time,
            increment: ((bar.perp_delta / perp_scale) - (bar.spot_delta / spot_scale)) * opposition
                / 2.0,
            opposition_quality: opposition,
            activity_quality: activity_ratio,
        }
    }

    fn median_activity(bars: &VecDeque<FlowBar>, perp: bool) -> Option<f64> {
        let mut values = bars
            .iter()
            .map(|bar| {
                if perp {
                    bar.perp_quote_volume
                } else {
                    bar.spot_quote_volume
                }
            })
            .filter(|value| value.is_finite() && *value > 0.0)
            .collect::<Vec<_>>();
        if values.is_empty() {
            return None;
        }
        values.sort_unstable_by(f64::total_cmp);
        Some(Self::quantile_sorted(&values, 0.5))
    }

    fn expire_before(&mut self, open_time: u64) {
        let baseline_cutoff = open_time.saturating_sub(self.baseline_seconds);
        while self
            .activity_bars
            .front()
            .is_some_and(|bar| bar.open_time <= baseline_cutoff)
        {
            let _ = self.activity_bars.pop_front();
        }
        while self
            .relative_history
            .front()
            .is_some_and(|(time, _)| *time <= baseline_cutoff)
        {
            let _ = self.relative_history.pop_front();
        }

        let fast_cutoff = open_time.saturating_sub(self.fast_window_seconds);
        while self
            .increments
            .front()
            .is_some_and(|contribution| contribution.open_time <= fast_cutoff)
        {
            if let Some(expired) = self.increments.pop_front() {
                self.fast_flow -= expired.increment;
            }
        }
    }

    #[cfg(test)]
    fn relative_position(&self, value: f64) -> f64 {
        let Some((low, median, high)) = self.baseline_quantiles() else {
            return 0.0;
        };
        let denominator = if value >= median {
            high - median
        } else {
            median - low
        };
        if denominator <= f64::EPSILON {
            0.0
        } else {
            ((value - median) / denominator).clamp(-1.0, 1.0)
        }
    }

    fn continuous_confidence(&self, value: f64) -> f64 {
        let Some((low, median, high)) = self.baseline_quantiles() else {
            return 0.0;
        };
        if high - low <= f64::EPSILON {
            return 0.0;
        }
        let setup = Self::relative_position_from_quantiles(value, low, median, high);
        let zero_scale = low.abs().max(high.abs()).max(f64::EPSILON);
        let direction = (2.0 * value / zero_scale).tanh();
        if direction.abs() <= f64::EPSILON {
            return 0.0;
        }

        let aligned_extremity = setup * direction;
        let extremity = Self::logistic(10.0 * (aligned_extremity - 0.65));
        let opposition = Self::mean_quality(&self.increments, true);
        let activity = Self::mean_quality(&self.increments, false);
        let reversal = self.reversal_quality(value, direction);
        let confidence = extremity.powf(EXTREMITY_WEIGHT)
            * opposition.powf(OPPOSITION_WEIGHT)
            * reversal.powf(REVERSAL_WEIGHT)
            * activity.powf(ACTIVITY_WEIGHT);
        direction * confidence.clamp(0.0, 1.0)
    }

    fn baseline_quantiles(&self) -> Option<(f64, f64, f64)> {
        if self.relative_history.len() < MIN_FLOW_BASELINE_SAMPLES {
            return None;
        }
        let mut values = self
            .relative_history
            .iter()
            .map(|(_, value)| *value)
            .filter(|value| value.is_finite())
            .collect::<Vec<_>>();
        if values.len() < MIN_FLOW_BASELINE_SAMPLES {
            return None;
        }
        values.sort_unstable_by(f64::total_cmp);
        Some((
            Self::quantile_sorted(&values, 0.05),
            Self::quantile_sorted(&values, 0.5),
            Self::quantile_sorted(&values, 0.95),
        ))
    }

    fn relative_position_from_quantiles(value: f64, low: f64, median: f64, high: f64) -> f64 {
        let denominator = if value >= median {
            high - median
        } else {
            median - low
        };
        if denominator <= f64::EPSILON {
            0.0
        } else {
            ((value - median) / denominator).clamp(-1.0, 1.0)
        }
    }

    fn mean_quality(contributions: &VecDeque<FlowContribution>, opposition: bool) -> f64 {
        if contributions.is_empty() {
            return 0.0;
        }
        let total = contributions
            .iter()
            .map(|contribution| {
                if opposition {
                    contribution.opposition_quality
                } else {
                    contribution.activity_quality
                }
            })
            .sum::<f64>();
        (total / contributions.len() as f64).clamp(0.0, 1.0)
    }

    fn reversal_quality(&self, value: f64, direction: f64) -> f64 {
        let Some((_, reference)) = self
            .relative_history
            .iter()
            .rev()
            .nth(REVERSAL_VELOCITY_LAG_BARS.saturating_sub(1))
        else {
            return 0.0;
        };
        let change = value - *reference;
        let history = self
            .relative_history
            .iter()
            .map(|(_, historical)| *historical)
            .filter(|historical| historical.is_finite())
            .collect::<Vec<_>>();
        let mut changes = history
            .windows(REVERSAL_VELOCITY_LAG_BARS + 1)
            .map(|window| (window[REVERSAL_VELOCITY_LAG_BARS] - window[0]).abs())
            .filter(|delta| delta.is_finite() && *delta > f64::EPSILON)
            .collect::<Vec<_>>();
        let scale = if changes.is_empty() {
            change.abs()
        } else {
            changes.sort_unstable_by(f64::total_cmp);
            Self::quantile_sorted(&changes, 0.95)
        };
        if scale <= f64::EPSILON {
            return 0.5;
        }
        let toward_neutral_velocity = -direction * change / scale;
        Self::logistic(5.0 * toward_neutral_velocity)
    }

    fn logistic(value: f64) -> f64 {
        if value >= 0.0 {
            1.0 / (1.0 + (-value).exp())
        } else {
            let exp = value.exp();
            exp / (1.0 + exp)
        }
    }

    fn quantile_sorted(values: &[f64], quantile: f64) -> f64 {
        let position = quantile.clamp(0.0, 1.0) * (values.len().saturating_sub(1) as f64);
        let lower = position.floor() as usize;
        let upper = position.ceil() as usize;
        let weight = position - lower as f64;
        values[lower] * (1.0 - weight) + values[upper] * weight
    }
}

/// Durable state for cumulative flow metrics. Candle-local state is intentionally excluded.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowMetricCheckpoint {
    pub schema_version: u16,
    pub saved_at_ms: u64,
    pub session_start_ms: u64,
    pub spot_pressure: SpotPressureSnapshot,
    pub cumulative_buy_liquidations: f64,
    pub cumulative_sell_liquidations: f64,
    pub last_spot_update_ms: Option<u64>,
    pub last_liquidation_update_ms: Option<u64>,
}

/// Helper function to get the current Unix timestamp (in milli-seconds)
fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::{
        weekly_session_anchor_ms, EnhancedCandlestickBuilder, FlowBar, FlowContribution,
        FlowImbalanceWindow, FlowSample, TradeType,
    };
    use crate::math::types::{
        Candle, HistoricalMinute, HistoricalOpenInterest, HistoricalUsdPremium, MetricSource,
    };

    #[test]
    fn liquidation_delta_is_signed_quote_notional() {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let after_buy = builder.process_liquidation(250_000.0, true, 1_704_121_200_000);
        assert_eq!(after_buy.cumulative_delta, 250_000.0);
        assert_eq!(after_buy.buy_liquidations, 250_000.0);

        let after_sell = builder.process_liquidation(400_000.0, false, 1_704_121_201_000);
        assert_eq!(after_sell.cumulative_delta, -150_000.0);
        assert_eq!(after_sell.sell_liquidations, 400_000.0);
    }

    #[test]
    fn flow_metrics_reset_at_the_weekly_session_boundary() {
        // 2024-01-01 13:29:59 UTC and 13:30:00 UTC.
        let before = 1_704_115_799_000;
        let after = 1_704_115_800_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let first = builder.process_liquidation(100.0, true, before);
        assert_eq!(first.cumulative_delta, 100.0);
        let reset = builder.process_liquidation(25.0, false, after);
        assert_eq!(reset.cumulative_delta, -25.0);
        assert_ne!(
            weekly_session_anchor_ms(before, builder.session_start),
            weekly_session_anchor_ms(after, builder.session_start)
        );

        let late_previous_session = builder.process_liquidation(1_000.0, true, before);
        assert_eq!(late_previous_session.cumulative_delta, -25.0);
    }

    #[test]
    fn relative_flow_increment_requires_genuine_opposition() {
        let opposing = FlowImbalanceWindow::normalized_contribution(
            FlowBar {
                open_time: 0,
                perp_delta: 200.0,
                spot_delta: -20.0,
                perp_quote_volume: 1_000.0,
                spot_quote_volume: 100.0,
            },
            1_000.0,
            100.0,
        );
        assert!((opposing.increment - 0.2).abs() < 1e-12);
        assert_eq!(opposing.opposition_quality, 1.0);
        assert_eq!(opposing.activity_quality, 1.0);

        let unbalanced_opposition = FlowImbalanceWindow::normalized_contribution(
            FlowBar {
                open_time: 0,
                perp_delta: 200.0,
                spot_delta: -2.0,
                perp_quote_volume: 1_000.0,
                spot_quote_volume: 100.0,
            },
            1_000.0,
            100.0,
        );
        assert!(unbalanced_opposition.increment > 0.0);
        assert!(unbalanced_opposition.increment < opposing.increment * 0.2);
        assert!(unbalanced_opposition.opposition_quality < 0.2);

        let same_direction = FlowImbalanceWindow::normalized_contribution(
            FlowBar {
                open_time: 0,
                perp_delta: -100.0,
                spot_delta: -30.0,
                perp_quote_volume: 1_000.0,
                spot_quote_volume: 100.0,
            },
            1_000.0,
            100.0,
        );
        assert!(same_direction.increment.abs() < 1e-12);
        assert_eq!(same_direction.opposition_quality, 0.0);
    }

    #[test]
    fn five_minute_relative_flow_accumulates_and_expires_by_time() {
        let mut window = FlowImbalanceWindow::new(5, 2, 10);
        window.push(FlowSample {
            open_time: 9_240,
            perp_delta: 200.0,
            spot_delta: -200.0,
            perp_quote_volume: 200.0,
            spot_quote_volume: 200.0,
        });
        assert!((window.snapshot().raw - 1.0).abs() < 1e-12);

        window.push(FlowSample {
            open_time: 9_540,
            perp_delta: -200.0,
            spot_delta: 200.0,
            perp_quote_volume: 200.0,
            spot_quote_volume: 200.0,
        });
        assert!(window.snapshot().raw.abs() < 1e-12);

        window.push(FlowSample {
            open_time: 9_840,
            perp_delta: -200.0,
            spot_delta: 200.0,
            perp_quote_volume: 200.0,
            spot_quote_volume: 200.0,
        });
        assert!((window.snapshot().raw + 2.0).abs() < 1e-12);
    }

    #[test]
    fn robust_relative_scale_uses_asymmetric_tail_percentiles() {
        let mut window = FlowImbalanceWindow::new(5, 36, 1_440);
        window.relative_history = (-150..=150)
            .map(|value| ((value + 150) as u64, value as f64))
            .collect();
        let positive = window.relative_position(75.0);
        assert!(positive > 0.5 && positive < 0.6);

        let negative = window.relative_position(-75.0);
        assert!(negative < -0.5 && negative > -0.6);

        assert_eq!(window.relative_position(1_000.0), 1.0);
    }

    #[test]
    fn continuous_confidence_rewards_opposing_flow_that_is_reversing() {
        let mut window = FlowImbalanceWindow::new(5, 36, 1_440);
        window.relative_history = (-150..=150)
            .map(|value| ((value + 150) as u64, value as f64))
            .chain([(400, -150.0), (401, -140.0), (402, -130.0)])
            .collect();
        window.increments = (0..36)
            .map(|open_time| FlowContribution {
                open_time,
                increment: 0.0,
                opposition_quality: 1.0,
                activity_quality: 1.0,
            })
            .collect();

        let blue_reversal = window.continuous_confidence(-100.0);
        let continuing_selloff = window.continuous_confidence(-200.0);
        assert!(blue_reversal < 0.0);
        assert!(blue_reversal.abs() > continuing_selloff.abs() * 5.0);

        for contribution in &mut window.increments {
            contribution.opposition_quality = 0.0;
        }
        assert_eq!(window.continuous_confidence(-100.0), 0.0);
    }

    #[test]
    fn trade_cvd_resets_after_finalizing_the_week_boundary_candle() {
        let before = 1_704_115_799_000;
        let after = 1_704_115_800_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let _ = builder.process_trade(100.0, 1.0, true, before, TradeType::Perp);
        let _ = builder.process_trade(100.0, 1.0, false, before, TradeType::Spot);

        let previous = builder
            .process_trade(100.0, 2.0, true, after, TradeType::Perp)
            .expect("previous-session candle");
        assert_eq!(previous.cumulative_perp_volume_delta, 100.0);
        assert_eq!(previous.cumulative_spot_volume_delta, -100.0);

        let _ = builder.process_trade(100.0, 0.5, false, after + 1_000, TradeType::Spot);
        let current = builder
            .process_trade(100.0, 1.0, true, after + 60_000, TradeType::Perp)
            .expect("current-session candle");
        assert_eq!(current.cumulative_perp_volume_delta, 200.0);
        assert_eq!(current.cumulative_spot_volume_delta, -50.0);
    }

    #[test]
    fn checkpoint_restores_only_the_current_session() {
        let now = 1_704_121_200_000;
        let mut source = EnhancedCandlestickBuilder::new(60);
        let _ = source.process_liquidation(250.0, true, now);
        let checkpoint = source.flow_metric_checkpoint(now + 1_000);

        let mut restored = EnhancedCandlestickBuilder::new(60);
        assert!(restored.restore_flow_metrics(&checkpoint, now + 2_000));
        assert_eq!(
            restored
                .process_liquidation(50.0, false, now + 3_000)
                .cumulative_delta,
            200.0
        );

        let next_week = now + 7 * 24 * 60 * 60 * 1_000;
        let mut expired = EnhancedCandlestickBuilder::new(60);
        assert!(!expired.restore_flow_metrics(&checkpoint, next_week));
    }

    #[test]
    fn suppressed_updates_do_not_change_checkpointed_spot_pressure() {
        let now = 1_704_121_200_000;
        let mut source = EnhancedCandlestickBuilder::new(60);
        source.update_order_book(99.0, 101.0);
        let _ = source.process_trade(100.0, 2.0, true, now, super::TradeType::Spot);
        let checkpoint = source.flow_metric_checkpoint(now + 1);

        let mut restored = EnhancedCandlestickBuilder::new(60);
        restored.update_order_book(99.0, 101.0);
        assert!(restored.restore_flow_metrics(&checkpoint, now + 2));
        let pressure_before_replay = restored.spot_pressure_calc.current_pressure().value;

        let _ = restored.process_trade_with_spot_pressure(
            100.0,
            2.0,
            true,
            now,
            super::TradeType::Spot,
            false,
        );
        assert_eq!(
            restored.spot_pressure_calc.current_pressure().value,
            pressure_before_replay
        );

        let _ = restored.process_trade_with_spot_pressure(
            100.0,
            1.0,
            true,
            now + 3,
            super::TradeType::Spot,
            true,
        );
        assert!(restored.spot_pressure_calc.current_pressure().value > pressure_before_replay);
    }

    #[test]
    fn spot_trade_cannot_create_a_candle_before_a_futures_price_exists() {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        assert!(builder
            .process_trade(64_000.0, 1.0, true, 1_704_121_200_000, TradeType::Spot)
            .is_none());
        assert!(builder.get_current_candle_data().is_none());

        assert!(builder
            .process_trade(64_010.0, 1.0, true, 1_704_121_201_000, TradeType::Perp)
            .is_none());
        let current = builder.get_current_candle_data().expect("futures candle");
        assert_eq!(current.candle.open, 64_010.0);
        assert_eq!(current.candle.spot_close, 64_000.0);
    }

    #[test]
    fn authoritative_price_history_is_marked_price_only_and_seeds_the_builder() {
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let candles = vec![
            (
                1_704_121_200_000,
                Candle {
                    open: 64_000.0,
                    high: 64_100.0,
                    low: 63_900.0,
                    close: 64_050.0,
                    volume: 1_000_000.0,
                    spot_close: 0.0,
                },
            ),
            (
                1_704_121_260_000,
                Candle {
                    open: 64_050.0,
                    high: 64_200.0,
                    low: 64_000.0,
                    close: 64_150.0,
                    volume: 2_000_000.0,
                    spot_close: 0.0,
                },
            ),
        ];
        let snapshot = builder.price_history_snapshot(&candles);
        assert_eq!(snapshot.len(), 2);
        assert!(snapshot.iter().all(|row| row.price_only));
        assert_eq!(snapshot[1].candle.close, 64_150.0);
        assert!(snapshot[1].bands.vwap > 64_000.0);

        let _ = builder.process_trade(64_140.0, 1.0, true, 1_704_121_320_000, TradeType::Spot);
        assert_eq!(
            builder
                .get_current_candle_data()
                .expect("seeded candle")
                .candle
                .open,
            64_150.0
        );
    }

    #[test]
    fn paired_klines_reconstruct_weekly_flow_premium_tape_and_oi() {
        let start = 1_704_121_200_000;
        let minute = |open_time_ms, close, quote_volume, taker_buy, trades| HistoricalMinute {
            open_time_ms,
            candle: Candle {
                open: close,
                high: close,
                low: close,
                close,
                volume: quote_volume,
                spot_close: 0.0,
            },
            number_of_trades: trades,
            taker_buy_quote_volume: taker_buy,
        };
        let futures = vec![
            minute(start, 101.0, 1_000.0, 600.0, 300),
            minute(start + 60_000, 102.0, 2_000.0, 800.0, 450),
        ];
        let spot = vec![
            minute(start, 100.0, 800.0, 300.0, 200),
            minute(start + 60_000, 100.0, 1_000.0, 700.0, 250),
        ];
        let oi = vec![HistoricalOpenInterest {
            timestamp_ms: start,
            value: 12_345.0,
        }];
        let premium = vec![
            HistoricalUsdPremium {
                timestamp_ms: start,
                basis_bps: 4.25,
                perp_price: 100_042.5,
                usd_spot_price: 100_000.0,
            },
            HistoricalUsdPremium {
                timestamp_ms: start + 60_000,
                basis_bps: -2.5,
                perp_price: 99_975.0,
                usd_spot_price: 100_000.0,
            },
        ];

        let mut builder = EnhancedCandlestickBuilder::new(60);
        let rows = builder.enriched_history_snapshot(&futures, &spot, &oi, &premium);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].tape.number_of_trades, 300);
        assert_eq!(rows[0].imbalance.perp_volume_delta, 200.0);
        assert_eq!(rows[0].imbalance.spot_volume_delta, -200.0);
        assert_eq!(rows[0].imbalance.perp_imbalance, 0.0);
        assert_eq!(rows[1].imbalance.perp_imbalance, 0.0);
        assert!((rows[0].premium.basis_bps - 4.25).abs() < 1e-12);
        assert_eq!(rows[0].imbalance.open_interest, 12_345.0);
        assert_eq!(
            rows[0].provenance.perp_imbalance,
            MetricSource::PairedKlines
        );
        assert_eq!(
            rows[0].provenance.open_interest,
            MetricSource::OpenInterestHistory
        );
        assert_eq!(rows[0].provenance.premium, MetricSource::UsdPremiumHistory);
    }

    #[test]
    fn tape_speed_counts_underlying_perpetual_prints_only() {
        let start = 1_704_121_200_000;
        let mut builder = EnhancedCandlestickBuilder::new(60);
        let _ = builder.process_trade_counted(100.0, 1.0, true, start, TradeType::Perp, 5);
        let _ = builder.process_trade_counted(99.9, 1.0, true, start + 1_000, TradeType::Spot, 20);
        let finalized = builder
            .process_trade_counted(101.0, 1.0, true, start + 60_000, TradeType::Perp, 3)
            .expect("completed first minute");
        assert_eq!(finalized.tape.number_of_trades, 5);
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

/// Enhanced candlestick builder with all indicators from PDF
#[derive(Debug)]
pub struct EnhancedCandlestickBuilder {
    current_candle: Option<Candle>,
    current_interval_time: Option<u64>,
    previous_candles: Vec<Candle>,
    vwap_candles: Vec<Candle>, // Separate vector for VWAP that resets weekly
    last_vwap_reset: u64,      // Timestamp of last VWAP reset
    flow_session_start: u64,
    session_start: NaiveTime,

    // Trade counts and volume deltas
    current_trade_count: u64,
    current_perp_volume_delta: f64,
    current_spot_volume_delta: f64,
    current_perp_quote_volume: f64,
    current_spot_quote_volume: f64,
    cumulative_perp_volume_delta: f64,
    cumulative_spot_volume_delta: f64,
    flow_imbalance_window: FlowImbalanceWindow,

    // Price tracking
    latest_spot_price: f64,
    latest_perp_price: f64, // Track latest perp price separately
    latest_bid: f64,
    latest_ask: f64,

    // Open interest tracking
    latest_open_interest: f64,
    open_interest_at_candle_start: f64,
    last_open_interest_update_time: u64,

    // Liquidations tracking
    cumulative_buy_liquidations: f64,
    cumulative_sell_liquidations: f64,
    current_candle_liquidations: f64,
    last_spot_update_ms: Option<u64>,
    last_liquidation_update_ms: Option<u64>,

    // Spot pressure calculator
    spot_pressure_calc: Arc<SpotPressureCalculator>,

    // Book balance tracking
    current_book_balance: BookBalance,

    // Configuration
    interval: Duration,
    last_computed_bands: DeviationBand,
    deviation_band_multiplier: f64,
}

#[derive(Debug)]
pub enum TradeType {
    Perp,
    Spot,
}

#[derive(Debug, Clone, Copy)]
struct TradeProcessingOptions {
    update_spot_pressure: bool,
    exchange_trade_count: u64,
}

impl EnhancedCandlestickBuilder {
    pub fn new(interval_secs: u64) -> Self {
        Self::with_config(interval_secs, &IndicatorConfig::default())
    }

    pub fn with_config(interval_secs: u64, config: &IndicatorConfig) -> Self {
        Self {
            current_candle: None,
            current_interval_time: None,
            previous_candles: Vec::with_capacity(1440), // 24 hours of 1-min candles
            vwap_candles: Vec::with_capacity(10080),    // 7 days of 1-min candles
            last_vwap_reset: 0,
            flow_session_start: 0,
            session_start: config.weekly_session_start_utc,
            current_trade_count: 0,
            current_perp_volume_delta: 0.0,
            current_spot_volume_delta: 0.0,
            current_perp_quote_volume: 0.0,
            current_spot_quote_volume: 0.0,
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
            flow_imbalance_window: FlowImbalanceWindow::new(
                config.flow_imbalance_bar_minutes,
                config.flow_imbalance_fast_bars,
                config.flow_imbalance_lookback_bars,
            ),
            latest_spot_price: 0.0,
            latest_perp_price: 0.0,
            latest_bid: 0.0,
            latest_ask: 0.0,
            latest_open_interest: 0.0,
            open_interest_at_candle_start: 0.0,
            last_open_interest_update_time: 0,
            cumulative_buy_liquidations: 0.0,
            cumulative_sell_liquidations: 0.0,
            current_candle_liquidations: 0.0,
            last_spot_update_ms: None,
            last_liquidation_update_ms: None,
            spot_pressure_calc: Arc::new(SpotPressureCalculator::with_config(
                config.volatility_window,
                config.spot_pressure_constant,
            )),
            current_book_balance: BookBalance::default(),
            interval: Duration::from_secs(interval_secs),
            last_computed_bands: DeviationBand {
                vwap: 0.0,
                std: 0.0,
                outer_upper: 0.0,
                outer_lower: 0.0,
                inner_upper: 0.0,
                inner_lower: 0.0,
            },
            deviation_band_multiplier: config.deviation_band_multiplier,
        }
    }

    /// Update order book metrics (bid/ask prices)
    pub fn update_order_book(&mut self, bid: f64, ask: f64) {
        self.latest_bid = bid;
        self.latest_ask = ask;
        self.spot_pressure_calc.update_mid_price(bid, ask);
    }

    /// Update book balance from order book depth
    pub fn update_book_balance(&mut self, balance: BookBalance) {
        self.current_book_balance = balance;
    }

    /// Seed price and weekly VWAP state from authoritative futures klines.
    pub fn seed_price_history(&mut self, candles: &[Candle]) {
        let Some(latest) = candles.last() else {
            return;
        };
        self.latest_perp_price = latest.close;
        self.previous_candles = candles.iter().rev().take(1440).cloned().collect();
        self.previous_candles.reverse();
        self.vwap_candles = candles.iter().rev().take(10080).cloned().collect();
        self.vwap_candles.reverse();
        self.last_computed_bands = super::deviation::calculate_deviation_band(
            &self.vwap_candles,
            self.deviation_band_multiplier,
        );
    }

    /// Build chart rows from authoritative futures klines. Trade-flow fields are deliberately
    /// unavailable: they cannot be reconstructed from OHLCV without synchronized raw feeds.
    pub fn price_history_snapshot(&mut self, candles: &[(u64, Candle)]) -> Vec<TotalData> {
        let candle_values: Vec<Candle> = candles.iter().map(|(_, candle)| candle.clone()).collect();
        self.seed_price_history(&candle_values);

        let mut sum_weights = 0.0;
        let mut sum_weighted_price = 0.0;
        let mut sum_weighted_squared = 0.0;
        candles
            .iter()
            .map(|(open_time_ms, candle)| {
                let typical_price = (candle.high + candle.low + candle.close) / 3.0;
                let weight = candle.volume.max(0.0);
                sum_weights += weight;
                sum_weighted_price += typical_price * weight;
                sum_weighted_squared += typical_price * typical_price * weight;

                let bands = if sum_weights > 0.0 {
                    let vwap = sum_weighted_price / sum_weights;
                    let variance = (sum_weighted_squared / sum_weights) - vwap * vwap;
                    let std = variance.max(0.0).sqrt();
                    let outer_upper = vwap + self.deviation_band_multiplier * std;
                    let outer_lower = vwap - self.deviation_band_multiplier * std;
                    DeviationBand {
                        vwap,
                        std,
                        outer_upper,
                        outer_lower,
                        inner_upper: (vwap + outer_upper) / 2.0,
                        inner_lower: (vwap + outer_lower) / 2.0,
                    }
                } else {
                    DeviationBand {
                        vwap: 0.0,
                        std: 0.0,
                        outer_upper: 0.0,
                        outer_lower: 0.0,
                        inner_upper: 0.0,
                        inner_lower: 0.0,
                    }
                };

                TotalData {
                    candle_open_time: open_time_ms / 1000,
                    current_time: open_time_ms.saturating_add(59_999),
                    candle: candle.clone(),
                    bands,
                    tape: TapeSpeed {
                        number_of_trades: 0,
                        relative_tape_speed: 0.0,
                    },
                    imbalance: PerpImbalance {
                        perp_imbalance: 0.0,
                        relative_perp_imbalance: 0.0,
                        open_interest: 0.0,
                        relative_open_interest: 0.0,
                        perp_volume_delta: 0.0,
                        spot_volume_delta: 0.0,
                    },
                    premium: UsdPremium::default(),
                    spot_pressure: Default::default(),
                    book_balance: Default::default(),
                    liquidations: Default::default(),
                    cumulative_perp_volume_delta: 0.0,
                    cumulative_spot_volume_delta: 0.0,
                    provenance: DataProvenance {
                        candle: MetricSource::FuturesKline,
                        bands: MetricSource::FuturesKline,
                        ..DataProvenance::default()
                    },
                    price_only: true,
                }
            })
            .collect()
    }

    /// Reconstruct the historical indicators that are fully determined by paired one-minute
    /// exchange klines. Event-only metrics remain unavailable and are identified as such by
    /// per-field provenance.
    pub fn enriched_history_snapshot(
        &mut self,
        futures: &[HistoricalMinute],
        spot: &[HistoricalMinute],
        open_interest: &[HistoricalOpenInterest],
        usd_premium: &[HistoricalUsdPremium],
    ) -> Vec<TotalData> {
        let output_start_ms = futures.first().map_or(0, |minute| minute.open_time_ms);
        self.enriched_history_snapshot_since(
            futures,
            spot,
            open_interest,
            usd_premium,
            output_start_ms,
        )
    }

    /// Reconstruct flow from the full input while emitting chart rows only from `output_start_ms`.
    /// This lets startup warm the five-day flow state without extending the weekly chart itself.
    pub fn enriched_history_snapshot_since(
        &mut self,
        futures: &[HistoricalMinute],
        spot: &[HistoricalMinute],
        open_interest: &[HistoricalOpenInterest],
        usd_premium: &[HistoricalUsdPremium],
        output_start_ms: u64,
    ) -> Vec<TotalData> {
        use std::collections::BTreeMap;

        let candle_values: Vec<Candle> =
            futures.iter().map(|minute| minute.candle.clone()).collect();
        self.seed_price_history(&candle_values);

        let spot_by_time: BTreeMap<u64, &HistoricalMinute> = spot
            .iter()
            .map(|minute| (minute.open_time_ms, minute))
            .collect();
        let premium_by_time: BTreeMap<u64, &HistoricalUsdPremium> = usd_premium
            .iter()
            .map(|sample| (sample.timestamp_ms, sample))
            .collect();
        let mut oi_samples = open_interest.to_vec();
        oi_samples.sort_unstable_by_key(|sample| sample.timestamp_ms);
        let mut oi_index = 0usize;
        let mut latest_oi = None;
        let mut cumulative_perp = 0.0;
        let mut cumulative_spot = 0.0;
        let mut sum_weights = 0.0;
        let mut sum_weighted_price = 0.0;
        let mut sum_weighted_squared = 0.0;
        let mut rows = Vec::with_capacity(futures.len());
        self.flow_imbalance_window.clear();

        for futures_minute in futures {
            if futures_minute.open_time_ms < output_start_ms {
                if let Some(spot_minute) = spot_by_time.get(&futures_minute.open_time_ms) {
                    let perp_delta =
                        2.0 * futures_minute.taker_buy_quote_volume - futures_minute.candle.volume;
                    let spot_delta =
                        2.0 * spot_minute.taker_buy_quote_volume - spot_minute.candle.volume;
                    self.flow_imbalance_window.push(FlowSample {
                        open_time: futures_minute.open_time_ms / 1000,
                        perp_delta,
                        spot_delta,
                        perp_quote_volume: futures_minute.candle.volume,
                        spot_quote_volume: spot_minute.candle.volume,
                    });
                } else {
                    self.flow_imbalance_window
                        .advance_to(futures_minute.open_time_ms / 1000);
                }
                continue;
            }
            let candle = &futures_minute.candle;
            let typical_price = (candle.high + candle.low + candle.close) / 3.0;
            let weight = candle.volume.max(0.0);
            sum_weights += weight;
            sum_weighted_price += typical_price * weight;
            sum_weighted_squared += typical_price * typical_price * weight;
            let bands = if sum_weights > 0.0 {
                let vwap = sum_weighted_price / sum_weights;
                let variance = (sum_weighted_squared / sum_weights) - vwap * vwap;
                let std = variance.max(0.0).sqrt();
                let outer_upper = vwap + self.deviation_band_multiplier * std;
                let outer_lower = vwap - self.deviation_band_multiplier * std;
                DeviationBand {
                    vwap,
                    std,
                    outer_upper,
                    outer_lower,
                    inner_upper: (vwap + outer_upper) / 2.0,
                    inner_lower: (vwap + outer_lower) / 2.0,
                }
            } else {
                DeviationBand {
                    vwap: 0.0,
                    std: 0.0,
                    outer_upper: 0.0,
                    outer_lower: 0.0,
                    inner_upper: 0.0,
                    inner_lower: 0.0,
                }
            };

            let close_time_ms = futures_minute.open_time_ms.saturating_add(59_999);
            let premium_observation = premium_by_time.get(&futures_minute.open_time_ms);
            let premium =
                premium_observation.map_or_else(UsdPremium::default, |sample| UsdPremium {
                    basis_bps: sample.basis_bps,
                    perp_price: sample.perp_price,
                    usd_spot_price: sample.usd_spot_price,
                    ..UsdPremium::default()
                });
            let premium_source = premium_observation.map_or(MetricSource::Unavailable, |_| {
                MetricSource::UsdPremiumHistory
            });
            while oi_index < oi_samples.len() && oi_samples[oi_index].timestamp_ms <= close_time_ms
            {
                latest_oi = Some(oi_samples[oi_index].value);
                oi_index += 1;
            }

            let Some(spot_minute) = spot_by_time.get(&futures_minute.open_time_ms) else {
                self.flow_imbalance_window
                    .advance_to(futures_minute.open_time_ms / 1000);
                rows.push(TotalData {
                    candle_open_time: futures_minute.open_time_ms / 1000,
                    current_time: close_time_ms,
                    candle: candle.clone(),
                    bands,
                    tape: TapeSpeed {
                        number_of_trades: futures_minute.number_of_trades,
                        relative_tape_speed: 0.0,
                    },
                    imbalance: PerpImbalance {
                        perp_imbalance: 0.0,
                        relative_perp_imbalance: 0.0,
                        open_interest: latest_oi.unwrap_or(0.0),
                        relative_open_interest: 0.0,
                        perp_volume_delta: 0.0,
                        spot_volume_delta: 0.0,
                    },
                    premium,
                    spot_pressure: Default::default(),
                    book_balance: Default::default(),
                    liquidations: Default::default(),
                    cumulative_perp_volume_delta: cumulative_perp,
                    cumulative_spot_volume_delta: cumulative_spot,
                    provenance: DataProvenance {
                        candle: MetricSource::FuturesKline,
                        bands: MetricSource::FuturesKline,
                        tape_speed: MetricSource::FuturesKline,
                        premium: premium_source,
                        open_interest: latest_oi.map_or(MetricSource::Unavailable, |_| {
                            MetricSource::OpenInterestHistory
                        }),
                        ..DataProvenance::default()
                    },
                    price_only: false,
                });
                continue;
            };

            let perp_delta = 2.0 * futures_minute.taker_buy_quote_volume - candle.volume;
            let spot_delta = 2.0 * spot_minute.taker_buy_quote_volume - spot_minute.candle.volume;
            cumulative_perp += perp_delta;
            cumulative_spot += spot_delta;
            self.flow_imbalance_window.push(FlowSample {
                open_time: futures_minute.open_time_ms / 1000,
                perp_delta,
                spot_delta,
                perp_quote_volume: candle.volume,
                spot_quote_volume: spot_minute.candle.volume,
            });
            let flow_imbalance = self.flow_imbalance_window.snapshot();
            let spot_close = spot_minute.candle.close;
            let mut enriched_candle = candle.clone();
            enriched_candle.spot_close = spot_close;

            rows.push(TotalData {
                candle_open_time: futures_minute.open_time_ms / 1000,
                current_time: close_time_ms,
                candle: enriched_candle,
                bands,
                tape: TapeSpeed {
                    number_of_trades: futures_minute.number_of_trades,
                    relative_tape_speed: 0.0,
                },
                imbalance: PerpImbalance {
                    perp_imbalance: flow_imbalance.raw,
                    relative_perp_imbalance: flow_imbalance.relative,
                    open_interest: latest_oi.unwrap_or(0.0),
                    relative_open_interest: 0.0,
                    perp_volume_delta: perp_delta,
                    spot_volume_delta: spot_delta,
                },
                premium,
                spot_pressure: Default::default(),
                book_balance: Default::default(),
                liquidations: Default::default(),
                cumulative_perp_volume_delta: cumulative_perp,
                cumulative_spot_volume_delta: cumulative_spot,
                provenance: DataProvenance {
                    candle: MetricSource::FuturesKline,
                    bands: MetricSource::FuturesKline,
                    tape_speed: MetricSource::FuturesKline,
                    perp_imbalance: MetricSource::PairedKlines,
                    premium: premium_source,
                    open_interest: latest_oi.map_or(MetricSource::Unavailable, |_| {
                        MetricSource::OpenInterestHistory
                    }),
                    ..DataProvenance::default()
                },
                price_only: false,
            });
        }

        self.seed_enriched_history(&rows);
        rows
    }

    #[must_use]
    pub fn flow_warmup_millis(&self) -> u64 {
        self.flow_imbalance_window
            .baseline_seconds
            .saturating_add(self.flow_imbalance_window.fast_window_seconds)
            .saturating_mul(1000)
    }

    /// Continue live cumulative indicators from the last authoritative historical row.
    pub fn seed_enriched_history(&mut self, rows: &[TotalData]) {
        let Some(latest) = rows.last() else {
            return;
        };
        let candles: Vec<Candle> = rows.iter().map(|row| row.candle.clone()).collect();
        self.seed_price_history(&candles);
        self.latest_perp_price = latest.candle.close;
        self.latest_spot_price = latest.candle.spot_close;
        self.latest_open_interest = latest.imbalance.open_interest;
        self.cumulative_perp_volume_delta = latest.cumulative_perp_volume_delta;
        self.cumulative_spot_volume_delta = latest.cumulative_spot_volume_delta;
    }

    fn current_flow_sample(&self, open_time: u64) -> FlowSample {
        FlowSample {
            open_time,
            perp_delta: self.current_perp_volume_delta,
            spot_delta: self.current_spot_volume_delta,
            perp_quote_volume: self.current_perp_quote_volume,
            spot_quote_volume: self.current_spot_quote_volume,
        }
    }

    fn current_flow_imbalance(&self) -> FlowImbalanceSnapshot {
        self.flow_imbalance_window.snapshot()
    }

    fn commit_current_flow(&mut self, open_time: u64) {
        self.flow_imbalance_window
            .push(self.current_flow_sample(open_time));
    }

    fn reset_cumulative_trade_flow(&mut self) {
        self.cumulative_perp_volume_delta = 0.0;
        self.cumulative_spot_volume_delta = 0.0;
    }

    fn ensure_flow_session(&mut self, event_time_ms: u64) -> bool {
        let session = weekly_session_anchor_ms(event_time_ms, self.session_start);
        if self.flow_session_start == 0 {
            self.flow_session_start = session;
            self.last_vwap_reset = session;
        } else if session < self.flow_session_start {
            tracing::warn!(
                event_time_ms,
                active_session_start_ms = self.flow_session_start,
                "ignored out-of-session flow event"
            );
            return false;
        } else if session > self.flow_session_start {
            self.flow_session_start = session;
            self.last_vwap_reset = session;
            self.vwap_candles.clear();
            self.spot_pressure_calc.reset();
            self.cumulative_buy_liquidations = 0.0;
            self.cumulative_sell_liquidations = 0.0;
            self.current_candle_liquidations = 0.0;
            self.last_spot_update_ms = None;
            self.last_liquidation_update_ms = None;
            tracing::info!(
                session_start_ms = session,
                "reset weekly Pecker dashboard flow session"
            );
        }
        true
    }

    #[must_use]
    pub fn flow_metric_checkpoint(&self, saved_at_ms: u64) -> FlowMetricCheckpoint {
        FlowMetricCheckpoint {
            schema_version: FLOW_CHECKPOINT_SCHEMA_VERSION,
            saved_at_ms,
            session_start_ms: self.flow_session_start,
            spot_pressure: self.spot_pressure_calc.snapshot(),
            cumulative_buy_liquidations: self.cumulative_buy_liquidations,
            cumulative_sell_liquidations: self.cumulative_sell_liquidations,
            last_spot_update_ms: self.last_spot_update_ms,
            last_liquidation_update_ms: self.last_liquidation_update_ms,
        }
    }

    #[must_use]
    pub fn session_start_for(&self, timestamp_ms: u64) -> u64 {
        weekly_session_anchor_ms(timestamp_ms, self.session_start)
    }

    /// Restore cumulative metrics only when the checkpoint belongs to the active weekly session.
    pub fn restore_flow_metrics(&mut self, checkpoint: &FlowMetricCheckpoint, now_ms: u64) -> bool {
        let current_session = weekly_session_anchor_ms(now_ms, self.session_start);
        if checkpoint.schema_version != FLOW_CHECKPOINT_SCHEMA_VERSION
            || checkpoint.session_start_ms != current_session
            || checkpoint.saved_at_ms > now_ms
            || !checkpoint.cumulative_buy_liquidations.is_finite()
            || !checkpoint.cumulative_sell_liquidations.is_finite()
            || checkpoint.cumulative_buy_liquidations < 0.0
            || checkpoint.cumulative_sell_liquidations < 0.0
            || !self.spot_pressure_calc.restore(&checkpoint.spot_pressure)
        {
            return false;
        }

        self.flow_session_start = checkpoint.session_start_ms;
        self.last_vwap_reset = checkpoint.session_start_ms;
        self.cumulative_buy_liquidations = checkpoint.cumulative_buy_liquidations;
        self.cumulative_sell_liquidations = checkpoint.cumulative_sell_liquidations;
        self.last_spot_update_ms = checkpoint.last_spot_update_ms;
        self.last_liquidation_update_ms = checkpoint.last_liquidation_update_ms;
        true
    }

    /// Process a liquidation event
    pub fn process_liquidation(
        &mut self,
        amount: f64,
        is_buy_liquidation: bool,
        event_time_ms: u64,
    ) -> LiquidationDelta {
        if !self.ensure_flow_session(event_time_ms) {
            return LiquidationDelta {
                cumulative_delta: self.cumulative_buy_liquidations
                    - self.cumulative_sell_liquidations,
                buy_liquidations: self.cumulative_buy_liquidations,
                sell_liquidations: self.cumulative_sell_liquidations,
                relative_delta: 0.0,
            };
        }
        let signed_amount = if is_buy_liquidation { amount } else { -amount };

        if is_buy_liquidation {
            self.cumulative_buy_liquidations += amount;
        } else {
            self.cumulative_sell_liquidations += amount;
        }

        self.current_candle_liquidations += signed_amount;
        self.last_liquidation_update_ms = Some(event_time_ms);

        LiquidationDelta {
            cumulative_delta: self.cumulative_buy_liquidations - self.cumulative_sell_liquidations,
            buy_liquidations: self.cumulative_buy_liquidations,
            sell_liquidations: self.cumulative_sell_liquidations,
            relative_delta: 0.0,
        }
    }

    /// Update open interest
    pub fn update_open_interest(&mut self, open_interest: f64) {
        let now = current_unix_time();

        // Log significant changes (> 0.01% change)
        let change_pct = if self.latest_open_interest != 0.0 {
            ((open_interest - self.latest_open_interest) / self.latest_open_interest * 100.0).abs()
        } else {
            100.0
        };

        if change_pct > 0.01 {
            tracing::debug!(
                "[OI UPDATE] {} -> {} BTC ({:.3}% change) at {}",
                self.latest_open_interest,
                open_interest,
                change_pct,
                now
            );
        }

        self.latest_open_interest = open_interest;
        self.last_open_interest_update_time = now;
    }

    /// Get latest open interest
    pub fn get_latest_open_interest(&self) -> f64 {
        self.latest_open_interest
    }

    fn current_live_provenance(&self) -> DataProvenance {
        DataProvenance {
            candle: MetricSource::LiveStream,
            bands: MetricSource::LiveStream,
            tape_speed: MetricSource::LiveStream,
            perp_imbalance: MetricSource::LiveStream,
            // USD premium is attached independently by the synchronized cross-venue sampler.
            premium: MetricSource::Unavailable,
            open_interest: if self.latest_open_interest > 0.0 {
                MetricSource::LiveStream
            } else {
                MetricSource::Unavailable
            },
            spot_pressure: self
                .last_spot_update_ms
                .map_or(MetricSource::Unavailable, |_| MetricSource::LiveStream),
            book_balance: if self.current_book_balance.mid_price > 0.0 {
                MetricSource::LiveStream
            } else {
                MetricSource::Unavailable
            },
            liquidation_delta: self
                .last_liquidation_update_ms
                .map_or(MetricSource::Unavailable, |_| MetricSource::LiveStream),
        }
    }

    /// Get the current in-progress candle as TotalData (for real-time updates)
    pub fn get_current_candle_data(&self) -> Option<TotalData> {
        if let (Some(candle), Some(interval_time)) =
            (&self.current_candle, self.current_interval_time)
        {
            let flow_imbalance = self.current_flow_imbalance();
            Some(TotalData {
                candle_open_time: interval_time,
                current_time: current_unix_time(),
                candle: candle.clone(),
                bands: self.last_computed_bands.clone(),
                tape: TapeSpeed {
                    number_of_trades: self.current_trade_count,
                    relative_tape_speed: 0.0, // Will be calculated by buffer
                },
                imbalance: PerpImbalance {
                    perp_imbalance: flow_imbalance.raw,
                    relative_perp_imbalance: flow_imbalance.relative,
                    open_interest: self.latest_open_interest,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                },
                premium: UsdPremium::default(),
                spot_pressure: self.spot_pressure_calc.current_pressure(),
                book_balance: self.current_book_balance.clone(),
                liquidations: LiquidationDelta {
                    cumulative_delta: self.cumulative_buy_liquidations
                        - self.cumulative_sell_liquidations,
                    buy_liquidations: self.cumulative_buy_liquidations,
                    sell_liquidations: self.cumulative_sell_liquidations.abs(),
                    relative_delta: 0.0,
                },
                cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                provenance: self.current_live_provenance(),
                price_only: false,
            })
        } else {
            None
        }
    }

    /// Process a trade and update indicators
    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
    ) -> Option<TotalData> {
        self.process_trade_counted(price, quantity, is_buy, trade_time_ms, trade_type, 1)
    }

    pub fn process_trade_counted(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
        exchange_trade_count: u64,
    ) -> Option<TotalData> {
        self.process_trade_with_spot_pressure_counted(
            price,
            quantity,
            is_buy,
            trade_time_ms,
            trade_type,
            TradeProcessingOptions {
                update_spot_pressure: true,
                exchange_trade_count,
            },
        )
    }

    pub(crate) fn process_trade_with_spot_pressure(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
        update_spot_pressure: bool,
    ) -> Option<TotalData> {
        self.process_trade_with_spot_pressure_counted(
            price,
            quantity,
            is_buy,
            trade_time_ms,
            trade_type,
            TradeProcessingOptions {
                update_spot_pressure,
                exchange_trade_count: 1,
            },
        )
    }

    fn process_trade_with_spot_pressure_counted(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        trade_type: TradeType,
        options: TradeProcessingOptions,
    ) -> Option<TotalData> {
        // Guard against invalid prices
        if price <= 0.0 {
            tracing::warn!("Invalid price {} received, skipping trade", price);
            return None;
        }

        let previous_flow_session = self.flow_session_start;
        let is_current_flow_session = self.ensure_flow_session(trade_time_ms);
        if !is_current_flow_session {
            return None;
        }
        let advanced_flow_session =
            previous_flow_session != 0 && self.flow_session_start > previous_flow_session;

        if matches!(trade_type, TradeType::Spot) {
            self.latest_spot_price = price;
        }

        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        // Process spot pressure for spot trades
        if options.update_spot_pressure
            && is_current_flow_session
            && matches!(trade_type, TradeType::Spot)
            && self.latest_bid > 0.0
            && self.latest_ask > 0.0
        {
            let _ = self.spot_pressure_calc.process_trade(
                price,
                quantity,
                is_buy,
                self.latest_bid,
                self.latest_ask,
            );
            self.last_spot_update_ms = Some(trade_time_ms);
        }

        // Spot-only persistence cannot establish a futures OHLC candle. Wait for an
        // authoritative futures price rather than emitting a sentinel-priced candle.
        if matches!(trade_type, TradeType::Spot) && self.latest_perp_price <= 0.0 {
            return None;
        }

        match self.current_interval_time {
            // Same interval: update existing candle
            Some(current_time) if current_time == interval_start => {
                if let Some(candle) = &mut self.current_candle {
                    match trade_type {
                        TradeType::Perp => {
                            // Only update OHLC for perp trades
                            self.latest_perp_price = price;
                            candle.high = candle.high.max(price);
                            candle.low = candle.low.min(price);
                            candle.close = price;
                            candle.volume += price * quantity;
                            let delta = if is_buy {
                                price * quantity
                            } else {
                                -price * quantity
                            };
                            self.current_perp_volume_delta += delta;
                            self.current_perp_quote_volume += price * quantity;
                            self.cumulative_perp_volume_delta += delta;
                            self.current_trade_count = self
                                .current_trade_count
                                .saturating_add(options.exchange_trade_count);
                        }
                        TradeType::Spot => {
                            // For spot trades, only update spot price
                            self.latest_spot_price = price;
                            candle.spot_close = price;

                            let delta = if is_buy {
                                price * quantity
                            } else {
                                -price * quantity
                            };
                            self.current_spot_volume_delta += delta;
                            self.current_spot_quote_volume += price * quantity;
                            self.cumulative_spot_volume_delta += delta;
                        }
                    }
                }
                None
            }
            // New interval: finalize old candle, start new
            Some(_) => {
                let candle_open_time = self.current_interval_time.unwrap();
                let mut finalized = self.current_candle.take().unwrap();

                // Clamp any zero or negative lows
                if finalized.low <= 0.0 {
                    finalized.low = finalized.open;
                }

                self.previous_candles.push(finalized.clone());

                // Keep only last 1440 candles (24 hours of 1-min candles)
                if self.previous_candles.len() > 1440 {
                    let _ = self.previous_candles.remove(0);
                }

                let now = current_unix_time();

                // Add to VWAP candles
                self.vwap_candles.push(finalized.clone());

                // Keep max 7 days of candles for VWAP (safety limit)
                if self.vwap_candles.len() > 10080 {
                    let _ = self.vwap_candles.remove(0);
                }

                // Compute deviation bands using VWAP candles (weekly reset)
                self.last_computed_bands = super::deviation::calculate_deviation_band(
                    &self.vwap_candles,
                    self.deviation_band_multiplier,
                );

                self.commit_current_flow(candle_open_time);
                self.flow_imbalance_window.advance_to(interval_start);
                let provenance = self.current_live_provenance();
                let flow_imbalance = self.current_flow_imbalance();
                let total_data = TotalData {
                    candle_open_time,
                    current_time: now,
                    candle: finalized,
                    bands: self.last_computed_bands.clone(),
                    tape: TapeSpeed {
                        number_of_trades: self.current_trade_count,
                        relative_tape_speed: 0.0,
                    },
                    imbalance: PerpImbalance {
                        perp_imbalance: flow_imbalance.raw,
                        relative_perp_imbalance: flow_imbalance.relative,
                        open_interest: self.latest_open_interest,
                        relative_open_interest: 0.0,
                        perp_volume_delta: self.current_perp_volume_delta,
                        spot_volume_delta: self.current_spot_volume_delta,
                    },
                    premium: UsdPremium::default(),
                    spot_pressure: self.spot_pressure_calc.current_pressure(),
                    book_balance: self.current_book_balance.clone(),
                    liquidations: LiquidationDelta {
                        cumulative_delta: self.cumulative_buy_liquidations
                            - self.cumulative_sell_liquidations,
                        buy_liquidations: self.cumulative_buy_liquidations,
                        sell_liquidations: self.cumulative_sell_liquidations.abs(),
                        relative_delta: 0.0,
                    },
                    cumulative_perp_volume_delta: self.cumulative_perp_volume_delta,
                    cumulative_spot_volume_delta: self.cumulative_spot_volume_delta,
                    provenance,
                    price_only: false,
                };

                if advanced_flow_session {
                    // Finalize the previous session's candle before resetting its cumulative CVD.
                    self.reset_cumulative_trade_flow();
                }

                // Start new candle
                self.start_new_candle(
                    interval_start,
                    price,
                    quantity,
                    is_buy,
                    trade_type,
                    options.exchange_trade_count,
                );

                Some(total_data)
            }
            // First trade ever: initialize candle
            None => {
                if advanced_flow_session {
                    self.reset_cumulative_trade_flow();
                }
                self.flow_imbalance_window.advance_to(interval_start);
                self.start_new_candle(
                    interval_start,
                    price,
                    quantity,
                    is_buy,
                    trade_type,
                    options.exchange_trade_count,
                );
                None
            }
        }
    }

    /// Helper to start a new candle
    fn start_new_candle(
        &mut self,
        interval_start: u64,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_type: TradeType,
        exchange_trade_count: u64,
    ) {
        self.current_interval_time = Some(interval_start);
        self.open_interest_at_candle_start = self.latest_open_interest;
        self.current_trade_count = 0;
        self.current_candle_liquidations = 0.0;

        // Tape speed is the number of underlying perpetual-futures prints, not the number of
        // compressed WebSocket messages and not a mixture of spot and futures activity.
        if matches!(trade_type, TradeType::Perp) {
            self.current_trade_count = exchange_trade_count;
        }

        // Calculate deltas for the new trade
        let perp_delta = if let TradeType::Perp = trade_type {
            if is_buy {
                price * quantity
            } else {
                -price * quantity
            }
        } else {
            0.0
        };

        let spot_delta = if let TradeType::Spot = trade_type {
            if is_buy {
                price * quantity
            } else {
                -price * quantity
            }
        } else {
            0.0
        };

        self.current_perp_volume_delta = perp_delta;
        self.current_spot_volume_delta = spot_delta;
        self.current_perp_quote_volume = if matches!(trade_type, TradeType::Perp) {
            price * quantity
        } else {
            0.0
        };
        self.current_spot_quote_volume = if matches!(trade_type, TradeType::Spot) {
            price * quantity
        } else {
            0.0
        };
        self.cumulative_perp_volume_delta += perp_delta;
        self.cumulative_spot_volume_delta += spot_delta;

        // Initialize candle based on trade type
        match trade_type {
            TradeType::Perp => {
                self.latest_perp_price = price;
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    spot_close: self.latest_spot_price,
                    volume: price * quantity,
                });
            }
            TradeType::Spot => {
                self.latest_spot_price = price;
                // For spot-initiated candles, use last perp price for OHLC
                // The OHLC will be updated when the first perp trade arrives
                self.current_candle = Some(Candle {
                    open: self.latest_perp_price, // Use last perp price
                    high: self.latest_perp_price,
                    low: self.latest_perp_price,
                    close: self.latest_perp_price, // Will be overwritten by first perp trade
                    spot_close: self.latest_spot_price,
                    volume: 0.0, // No perp volume yet
                });
            }
        }
    }
}
