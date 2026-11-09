use backend::api::protocol::WebSocketMessage;
use criterion::{criterion_group, criterion_main, Criterion};
use std::hint::black_box;

fn bench_websocket_serialization(c: &mut Criterion) {
    let msg = WebSocketMessage::CandleUpdate {
        revision: 1,
        time: backend::domain::time::UnixMillis(1700000000000),
        open: 100.0,
        high: 110.0,
        low: 90.0,
        close: 105.0,
        volume: 12.5,
    };

    c.bench_function("websocket_serialization_candle", |b| {
        b.iter(|| {
            let serialized = serde_json::to_string(&msg).unwrap();
            black_box(serialized);
        })
    });
}

criterion_group!(benches, bench_websocket_serialization);
criterion_main!(benches);
