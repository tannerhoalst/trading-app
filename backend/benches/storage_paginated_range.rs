use backend::storage::{DataStorage, StorageSettings, StoredTrade};
use chrono::Utc;
use criterion::{criterion_group, criterion_main, Criterion};
use std::hint::black_box;
use std::time::Duration;
use tempfile::tempdir;

fn bench_storage_paginated_range(c: &mut Criterion) {
    let dir = tempdir().unwrap();
    let storage = DataStorage::new(
        dir.path(),
        StorageSettings {
            buffer_size: 1024,
            flush_interval_secs: 1,
            fsync_on_flush: false,
        },
    )
    .unwrap();

    for i in 0..50_000 {
        let trade = StoredTrade::new(10000 + i, 100000000, i % 2 == 0, 1700000000000 + i);
        storage.add_trade(trade).unwrap();
    }

    storage.flush().unwrap();
    std::thread::sleep(Duration::from_millis(200));

    let today = Utc::now().format("%Y-%m-%d").to_string();

    c.bench_function("storage_paginated_range_10k", |b| {
        b.iter(|| {
            let result = storage
                .load_date_range_paginated(&today, &today, 0, 10_000, false)
                .unwrap();
            black_box(result.trades.len());
        })
    });
}

criterion_group!(benches, bench_storage_paginated_range);
criterion_main!(benches);
