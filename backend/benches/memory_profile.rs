use backend::domain::{Candle, DataProvenance, DeviationBand, TotalData};
use backend::storage::minute_buffer::RollingWeeklyData;
use criterion::{criterion_group, criterion_main, Criterion};
use std::hint::black_box;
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
        },
        bands: DeviationBand {
            vwap: 100.0,
            std: 0.0,
            outer_upper: 0.0,
            outer_lower: 0.0,
            inner_upper: 0.0,
            inner_lower: 0.0,
        },
        band_moment: None,
        open_interest: 0.0,
        open_interest_ohlc: None,
        derivatives: Default::default(),
        trade_delta: None,
        cumulative_perp_volume_delta: 0.0,
        cumulative_spot_volume_delta: 0.0,
        provenance: DataProvenance::default(),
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
                let capacity = 10_080;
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
