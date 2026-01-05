use backend::websocket::outbound::WebSocketMessage;
use criterion::{black_box, criterion_group, criterion_main, Criterion};

fn bench_websocket_serialization(c: &mut Criterion) {
    let msg = WebSocketMessage::CandleUpdate {
        time: 1700000000000,
        open: 100.0,
        high: 110.0,
        low: 90.0,
        close: 105.0,
        volume: 12.5,
        tape_speed: 42,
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
