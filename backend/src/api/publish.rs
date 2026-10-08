use crate::{
    api::protocol::{HistoricalPayload, WebSocketMessage},
    app::market::MarketContext,
    domain::{time::wire_time, TotalData},
    error::{Result, TradingError},
};
use serde_json::Value;
pub(crate) async fn send_system_event(
    ctx: &MarketContext,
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
        let _ = ctx.live_tx.send(json);
    }
}

pub(crate) async fn broadcast_historical_snapshot(ctx: &MarketContext) -> Result<()> {
    let mut snapshot = {
        let buffer = ctx.buffer.lock().await;
        buffer.get_deduplicated_candles()
    };
    for item in &mut snapshot {
        item.candle_open_time = wire_time(item.candle_open_time);
        item.current_time = wire_time(item.current_time);
    }

    let payload = HistoricalPayload::new(snapshot);

    let json = serde_json::to_string(&payload).map_err(|e| {
        TradingError::SystemError(format!("Failed to serialize historical payload: {}", e))
    })?;

    let _ = ctx.live_tx.send(json);

    Ok(())
}

/// Broadcasts complete updates for all indicators when data changes
pub(crate) async fn broadcast_all_updates(ctx: &MarketContext, total_data: &TotalData) {
    use crate::api::protocol::WebSocketMessage;
    let time = wire_time(total_data.candle_open_time);
    // Send candle update
    let candle_msg = WebSocketMessage::CandleUpdate {
        time,
        open: total_data.candle.open,
        high: total_data.candle.high,
        low: total_data.candle.low,
        close: total_data.candle.close,
        volume: total_data.candle.volume,
    };

    if let Ok(json) = candle_msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }

    let cvd_msg = WebSocketMessage::CvdUpdate {
        time,
        trade_delta: total_data.trade_delta,
        perp_cvd: total_data.cumulative_perp_volume_delta,
        spot_cvd: total_data.cumulative_spot_volume_delta,
    };

    if let Ok(json) = cvd_msg.to_json() {
        let _ = ctx.live_tx.send(json);
    }

    // Send bands update
    if total_data.bands.vwap != 0.0 || total_data.band_moment.is_some() {
        let bands_msg = WebSocketMessage::BandsUpdate {
            time,
            band_moment: total_data.band_moment,
            vwap: total_data.bands.vwap,
            std: total_data.bands.std,
            outer_upper: total_data.bands.outer_upper,
            outer_lower: total_data.bands.outer_lower,
            inner_upper: total_data.bands.inner_upper,
            inner_lower: total_data.bands.inner_lower,
        };

        if let Ok(json) = bands_msg.to_json() {
            let _ = ctx.live_tx.send(json);
        }
    }
}
