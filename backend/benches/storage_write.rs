use criterion::{criterion_group, criterion_main, Criterion};
use std::time::Instant;

use backend::storage::{DataStorage, StoredTrade, StorageSettings};

fn bench_storage_append(c: &mut Criterion) {
    let batch_size = 10_000u64;

    c.bench_function("storage_append_10k", |b| {
        b.iter_custom(|iters| {
            let start = Instant::now();
            for _ in 0..iters {
                let dir = tempfile::tempdir().unwrap();
                let settings = StorageSettings {
                    buffer_size: (batch_size as usize) * 2,
                    flush_interval_secs: 60,
                    fsync_on_flush: false,
                };
                let storage = DataStorage::new(dir.path(), settings).unwrap();
                let base_ts = 1_700_000_000_000u64;
                for i in 0..batch_size {
                    let trade = StoredTrade::new(100_00, 1_000_000, false, base_ts + i);
                    storage.store_trade(trade).unwrap();
                }
                drop(storage);
            }
            start.elapsed()
        })
    });
}

criterion_group!(benches, bench_storage_append);
criterion_main!(benches);
