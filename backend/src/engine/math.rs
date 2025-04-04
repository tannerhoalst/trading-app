use once_cell::sync::Lazy;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub volume_delta: f64,
    pub timestamp: u64, // Candle start time in UNIX seconds
}

#[derive(Debug)]
pub struct CandlestickBuilder {
    current_candle: Option<Candle>,
    interval: Duration, // usually 60s
}

impl CandlestickBuilder {
    pub fn new(interval_secs: u64) -> Self {
        Self {
            current_candle: None,
            interval: Duration::from_secs(interval_secs),
        }
    }

    pub fn process_trade(
        &mut self,
        price: f64,
        quantity: f64,
        is_buy: bool,
        trade_time_ms: u64,
    ) -> Option<Candle> {
        let timestamp = trade_time_ms / 1000;
        let interval_start = timestamp - (timestamp % self.interval.as_secs());

        match &mut self.current_candle {
            Some(candle) if candle.timestamp == interval_start => {
                // Update existing candle
                candle.high = candle.high.max(price);
                candle.low = candle.low.min(price);
                candle.close = price;
                candle.volume += price * quantity;
                candle.volume_delta += if is_buy {
                    price * quantity
                } else {
                    price * -quantity
                };
                None
            }
            Some(old_candle) => {
                // Finalize old candle and start new one
                let finalized = old_candle.clone();
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: quantity,
                    volume_delta: if is_buy { quantity } else { -quantity },
                    timestamp: interval_start,
                });
                Some(finalized)
            }
            None => {
                // First trade ever
                self.current_candle = Some(Candle {
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: quantity,
                    volume_delta: if is_buy { quantity } else { -quantity },
                    timestamp: interval_start,
                });
                None
            }
        }
    }

    pub fn flush(&mut self) -> Option<Candle> {
        self.current_candle.take()
    }
}

// Shared global builder
static CANDLE_BUILDER: Lazy<Mutex<CandlestickBuilder>> = Lazy::new(|| {
    Mutex::new(CandlestickBuilder::new(60)) // 1-minute candles
});

// Public function to be called by Binance handler
pub fn process_trade(price: f64, quantity: f64, is_buy: bool, trade_time_ms: u64) {
    let mut builder = CANDLE_BUILDER.lock().unwrap();
    if let Some(finalized) = builder.process_trade(price, quantity, is_buy, trade_time_ms) {
        println!("Finalized Candle: {:?}", finalized);
        // TODO: write to file, store in DB, or broadcast via WebSocket
    }
}
