use crate::math::spot_pressure::{SpotPressureCalculator, SpotPressureSnapshot};
use crate::math::types::{
    BookBalance, Candle, DataProvenance, DeviationBand, HistoricalMinute, HistoricalOpenInterest,
    LiquidationDelta, MetricSource, PerpImbalance, PremiumIndex, TapeSpeed, TotalData,
};
use chrono::{DateTime, Datelike, Days, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

const FLOW_CHECKPOINT_SCHEMA_VERSION: u16 = 2;

#[derive(Debug, Clone)]
pub struct IndicatorConfig {
    pub volatility_window: usize,
    pub spot_pressure_constant: f64,
    pub weekly_session_start_utc: NaiveTime,
    pub deviation_band_multiplier: f64,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        Self {
            volatility_window: 100,
            spot_pressure_constant: 1.0,
            weekly_session_start_utc: NaiveTime::from_hms_opt(13, 30, 0).unwrap_or_default(),
            deviation_band_multiplier: 2.5,
        }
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
    use super::{weekly_session_anchor_ms, EnhancedCandlestickBuilder, TradeType};
    use crate::math::types::{Candle, HistoricalMinute, HistoricalOpenInterest, MetricSource};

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

        let mut builder = EnhancedCandlestickBuilder::new(60);
        let rows = builder.enriched_history_snapshot(&futures, &spot, &oi);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].tape.number_of_trades, 300);
        assert_eq!(rows[0].imbalance.perp_volume_delta, 200.0);
        assert_eq!(rows[0].imbalance.spot_volume_delta, -200.0);
        assert_eq!(rows[0].imbalance.perp_imbalance, 400.0);
        assert_eq!(rows[1].imbalance.perp_imbalance, -400.0);
        assert!((rows[0].premium.premium - 1.01).abs() < 1e-12);
        assert_eq!(rows[0].imbalance.open_interest, 12_345.0);
        assert_eq!(
            rows[0].provenance.perp_imbalance,
            MetricSource::PairedKlines
        );
        assert_eq!(
            rows[0].provenance.open_interest,
            MetricSource::OpenInterestHistory
        );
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

fn weekly_session_anchor_ms(timestamp_ms: u64, session_start: NaiveTime) -> u64 {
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
    cumulative_perp_volume_delta: f64,
    cumulative_spot_volume_delta: f64,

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
            cumulative_perp_volume_delta: 0.0,
            cumulative_spot_volume_delta: 0.0,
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
                    premium: PremiumIndex {
                        premium: 0.0,
                        relative_premium: 0.0,
                    },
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
    ) -> Vec<TotalData> {
        use std::collections::BTreeMap;

        let candle_values: Vec<Candle> =
            futures.iter().map(|minute| minute.candle.clone()).collect();
        self.seed_price_history(&candle_values);

        let spot_by_time: BTreeMap<u64, &HistoricalMinute> = spot
            .iter()
            .map(|minute| (minute.open_time_ms, minute))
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

        for futures_minute in futures {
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
            while oi_index < oi_samples.len() && oi_samples[oi_index].timestamp_ms <= close_time_ms
            {
                latest_oi = Some(oi_samples[oi_index].value);
                oi_index += 1;
            }

            let Some(spot_minute) = spot_by_time.get(&futures_minute.open_time_ms) else {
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
                    premium: PremiumIndex {
                        premium: 0.0,
                        relative_premium: 0.0,
                    },
                    spot_pressure: Default::default(),
                    book_balance: Default::default(),
                    liquidations: Default::default(),
                    cumulative_perp_volume_delta: cumulative_perp,
                    cumulative_spot_volume_delta: cumulative_spot,
                    provenance: DataProvenance {
                        candle: MetricSource::FuturesKline,
                        bands: MetricSource::FuturesKline,
                        tape_speed: MetricSource::FuturesKline,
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
                    perp_imbalance: cumulative_perp - cumulative_spot,
                    relative_perp_imbalance: 0.0,
                    open_interest: latest_oi.unwrap_or(0.0),
                    relative_open_interest: 0.0,
                    perp_volume_delta: perp_delta,
                    spot_volume_delta: spot_delta,
                },
                premium: PremiumIndex {
                    premium: candle.close / spot_close,
                    relative_premium: 0.0,
                },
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
                    premium: MetricSource::PairedKlines,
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

    /// Observe a spot trade without fabricating a futures candle or volume imbalance history.
    pub fn process_spot_pressure_only(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
        update_spot_pressure: bool,
    ) {
        if price <= 0.0 || quantity <= 0.0 {
            return;
        }
        self.latest_spot_price = price;
        if !update_spot_pressure {
            return;
        }
        let is_current_flow_session = self.ensure_flow_session(trade_time_ms);
        if is_current_flow_session && self.latest_bid > 0.0 && self.latest_ask > 0.0 {
            let _ = self.spot_pressure_calc.process_trade(
                price,
                quantity,
                is_buy,
                self.latest_bid,
                self.latest_ask,
            );
            self.last_spot_update_ms = Some(trade_time_ms);
        }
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
            premium: if self.latest_spot_price > 0.0 {
                MetricSource::LiveStream
            } else {
                MetricSource::Unavailable
            },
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
                    perp_imbalance: self.cumulative_perp_volume_delta
                        - self.cumulative_spot_volume_delta,
                    relative_perp_imbalance: 0.0,
                    open_interest: self.latest_open_interest,
                    relative_open_interest: 0.0,
                    perp_volume_delta: self.current_perp_volume_delta,
                    spot_volume_delta: self.current_spot_volume_delta,
                },
                premium: PremiumIndex {
                    premium: if self.latest_spot_price != 0.0 {
                        candle.close / self.latest_spot_price
                    } else {
                        0.0 // Use 0.0 to indicate no valid premium data yet
                    },
                    relative_premium: 0.0,
                },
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

        let is_current_flow_session = self.ensure_flow_session(trade_time_ms);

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

                // Store the close price before moving finalized
                let finalized_close = finalized.close;

                let provenance = self.current_live_provenance();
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
                        perp_imbalance: self.cumulative_perp_volume_delta
                            - self.cumulative_spot_volume_delta,
                        relative_perp_imbalance: 0.0,
                        open_interest: self.latest_open_interest,
                        relative_open_interest: 0.0,
                        perp_volume_delta: self.current_perp_volume_delta,
                        spot_volume_delta: self.current_spot_volume_delta,
                    },
                    premium: PremiumIndex {
                        premium: if self.latest_spot_price != 0.0 {
                            finalized_close / self.latest_spot_price
                        } else {
                            0.0 // Use 0.0 to indicate no valid premium data yet
                        },
                        relative_premium: 0.0,
                    },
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
