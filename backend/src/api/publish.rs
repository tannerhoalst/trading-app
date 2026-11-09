use crate::{
    api::protocol::{HistoricalPayload, WebSocketMessage},
    app::market::{MarketContext, MarketPublisher},
    domain::{time::UnixSeconds, TotalData},
    error::{Result, TradingError},
};
use serde_json::Value;
pub(crate) async fn send_system_event(
    publisher: &MarketPublisher,
    event: &str,
    status: &str,
    details: Option<String>,
    data: Option<Value>,
) {
    let message = WebSocketMessage::SystemEvent {
        event: event.to_string(),
        status: status.to_string(),
        details,
        data,
    };

    if let Ok(json) = message.to_json() {
        let _ = publisher.live_tx.send(json);
    }
}

pub(crate) async fn broadcast_historical_snapshot(ctx: &MarketContext) -> Result<()> {
    let snapshot = {
        let buffer = ctx.state.buffer.lock().await;
        buffer.get_deduplicated_candles()
    };

    let payload = HistoricalPayload::new(snapshot);

    let json = serde_json::to_string(&payload).map_err(|e| {
        TradingError::SystemError(format!("Failed to serialize historical payload: {}", e))
    })?;

    let _ = ctx.publisher.live_tx.send(json);

    Ok(())
}

/// Broadcasts complete updates for all indicators when data changes
pub(crate) async fn broadcast_all_updates(publisher: &MarketPublisher, total_data: &TotalData) {
    use crate::api::protocol::WebSocketMessage;
    let time = UnixSeconds(total_data.candle_open_time_secs).to_millis();
    // Send candle update
    let candle_msg = WebSocketMessage::CandleUpdate {
        revision: total_data.revisions.candle,
        time,
        open: total_data.candle.open,
        high: total_data.candle.high,
        low: total_data.candle.low,
        close: total_data.candle.close,
        volume: total_data.candle.volume,
    };

    if let Ok(json) = candle_msg.to_json() {
        let _ = publisher.live_tx.send(json);
    }

    let cvd_msg = WebSocketMessage::CvdUpdate {
        revision: total_data.revisions.trades,
        time,
        trade_delta: total_data.trade_delta,
    };

    if let Ok(json) = cvd_msg.to_json() {
        let _ = publisher.live_tx.send(json);
    }
}
