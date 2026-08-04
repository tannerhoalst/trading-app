use backend::math::rolling_week::RollingWeeklyData;
use backend::math::types::{
    BookBalance, Candle, DataProvenance, DeviationBand, LiquidationDelta, PerpImbalance,
    PremiumIndex, SpotPressure, TapeSpeed, TotalData,
};
use criterion::{black_box, criterion_group, criterion_main, Criterion};
use std::time::{Duration, Instant};

fn make_total_data(timestamp: u64) -> TotalData {
    TotalData {
        candle_open_time: timestamp,
        current_time: timestamp,
        candle: Candle {
            open: 100.0,
            high: 101.0,
            low: 99.0,
            close: 100.5,
            volume: 1.0,
            spot_close: 100.5,
        },
        bands: DeviationBand {
            vwap: 100.0,
            std: 0.0,
            outer_upper: 0.0,
            outer_lower: 0.0,
            inner_upper: 0.0,
            inner_lower: 0.0,
        },
        tape: TapeSpeed {
            number_of_trades: 1,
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
            premium: 1.0,
            relative_premium: 0.0,
        },
        spot_pressure: SpotPressure::default(),
        book_balance: BookBalance::default(),
        liquidations: LiquidationDelta::default(),
        cumulative_perp_volume_delta: 0.0,
        cumulative_spot_volume_delta: 0.0,
        provenance: DataProvenance::live(),
        price_only: false,
    }
}

fn bench_memory_profile(c: &mut Criterion) {
    c.bench_function("memory_profile_rolling_week_buffer", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::from_secs(0);
            for i in 0..iters {
                let before = if i == 0 {
                    sys_info::mem_info().ok()
                } else {
                    None
                };
                let start = Instant::now();
                let mut buffer = RollingWeeklyData::new();
                let capacity = buffer.capacity();
                let base_time = 1_700_000_000u64;

                for j in 0..capacity {
                    let timestamp = base_time + (j as u64) * 60;
                    buffer.push(make_total_data(timestamp));
                }

                if i == 0 {
                    let after = sys_info::mem_info().ok();
                    if let (Some(before), Some(after)) = (before, after) {
                        let before_bytes = (before.total - before.free) * 1024;
                        let after_bytes = (after.total - after.free) * 1024;
                        println!(
                            "RollingWeeklyData memory delta: {} bytes",
                            after_bytes as i64 - before_bytes as i64
                        );
                    }
                }

                total += start.elapsed();
                black_box(buffer.len());
            }
            total
        })
    });
}

criterion_group!(benches, bench_memory_profile);
criterion_main!(benches);
