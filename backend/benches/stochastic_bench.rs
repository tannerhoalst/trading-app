#![cfg(feature = "quant-lab")]
// Benchmarks are currently disabled because backend is a binary-only crate.
// To run benchmarks, the backend would need to expose a library target.

use criterion::{criterion_group, criterion_main};

fn dummy_benchmark(_c: &mut criterion::Criterion) {
    // Placeholder benchmark
}

criterion_group!(benches, dummy_benchmark);
criterion_main!(benches);
