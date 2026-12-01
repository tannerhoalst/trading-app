//! Emit the observable best bid/ask once per durable receipt, after applying the entire batch.
use super::{Engine, SCALE, STALE_MS};
use crate::orderbook::journal;
use serde_json::{json, Value};
fn decimal(value: i64) -> String {
    let raw = format!("{}.{:08}", value / SCALE, value % SCALE);
    raw.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub fn quote(
    engine: &Engine,
    receipt: &journal::Receipt,
    available: u64,
    now: u64,
) -> Option<Value> {
    best_quote(
        engine,
        format!("book:{}:{}", receipt.segment, receipt.offset),
        available,
        now,
    )
}

fn best_quote(engine: &Engine, id: String, available: u64, now: u64) -> Option<Value> {
    if !engine.synchronized
        || engine.exchange_ms > available
        || available > now
        || now - engine.exchange_ms > STALE_MS
    {
        return None;
    }
    let ((bp, bq), (ap, aq)) = engine.top()?;
    Some(json!({"id":id,"type":"market","symbol":"BTCUSDT",
        "venue":"binance","available_at_ms":available,"exchange_at_ms":engine.exchange_ms,
        "bids":[[decimal(bp),decimal(bq)]],"asks":[[decimal(ap),decimal(aq)]],"liquidity":"observed_best_bid_ask"}))
}

/// Freeze the full 30-second window exactly at a study cutoff. A receipt at the
/// cutoff is included, so finalize only when the next receipt is strictly later.
#[derive(Default)]
pub(crate) struct ScheduledBook {
    pub(crate) cutoff: Option<u64>,
    pub(crate) observation: Option<Value>,
}
impl ScheduledBook {
    pub(crate) fn before(
        &mut self,
        next: u64,
        engine: &Engine,
        receipt: Option<&journal::Receipt>,
    ) -> bool {
        let Some(cutoff) = next.checked_sub(1).and_then(crate::features::last_slot) else {
            return false;
        };
        if self.cutoff.is_some_and(|previous| previous >= cutoff) {
            return false;
        }
        self.cutoff = Some(cutoff);
        self.observation = receipt.and_then(|r| decision_book(engine, r, cutoff));
        true
    }
}
fn decision_book(engine: &Engine, receipt: &journal::Receipt, cutoff: u64) -> Option<Value> {
    if receipt.durable_available_at_ms > cutoff
        || cutoff - receipt.durable_available_at_ms > STALE_MS
    {
        return None;
    }
    let mut point = book_features(engine, cutoff)?;
    point["receipt_sha256"] = json!(receipt.sha256);
    point["capture_id"] = json!(receipt.capture_id);
    point["durable_available_at_ms"] = json!(receipt.durable_available_at_ms);
    Some(point)
}
fn book_features(engine: &Engine, cutoff: u64) -> Option<Value> {
    let features = engine.features(cutoff);
    if !features.synchronized {
        return None;
    }
    let ((bid, _), (ask, _)) = engine.top()?;
    let spread_bps = 20_000.0 * (ask - bid) as f64 / (ask as f64 + bid as f64);
    let ofi = features
        .windows
        .iter()
        .find(|w| w.milliseconds == 30_000)?
        .normalized_ofi;
    Some(
        json!({"as_of_ms":cutoff,"symbol":"BTCUSDT","venue":"binance","market":"perpetual",
        "input_received_ms":features.input_received_ms,
        "exchange_at_ms":features.exchange_ms,"spread_bps":spread_bps,"normalized_ofi_30s":ofi}),
    )
}
