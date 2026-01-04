use criterion::{black_box, criterion_group, criterion_main, Criterion};

use backend::websocket::outbound::WebSocketMessage;

fn bench_ws_serialization(c: &mut Criterion) {
    let msg = WebSocketMessage::CandleUpdate {
        time: 1700000000000,
        open: 100.0,
        high: 110.0,
        low: 90.0,
        close: 105.0,
        volume: 12.5,
        tape_speed: 42,
    };

    c.bench_function("ws_serialize_candle", |b| {
        b.iter(|| serde_json::to_string(black_box(&msg)).unwrap())
    });
}

criterion_group!(benches, bench_ws_serialization);
criterion_main!(benches);
