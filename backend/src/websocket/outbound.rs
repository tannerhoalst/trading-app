use crate::config::TlsPaths;
use crate::math::rolling_week::RollingWeeklyData;
use crate::math::trades::EnhancedCandlestickBuilder;
use crate::math::volume_profile::{VolumeProfile, VolumeProfileSnapshot};
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::State,
    response::IntoResponse,
    routing::get,
    Router,
};
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use metrics::counter;
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch, Mutex};
use tracing::{error, info, warn};

/// Payload for relative value range updates.
/// Sent when min/max extremes change, containing only the new ranges for frontend to calculate relative values.
#[derive(Debug, Serialize)]
pub struct RelativeRangesPayload {
    pub schema_version: u16,
    pub r#type: String,
    pub ranges: RelativeRanges,
}

#[derive(Debug, Serialize)]
pub struct RelativeRanges {
    pub tape_speed: RangeValues,
    pub open_interest: RangeValues,
    pub perp_imbalance: AbsoluteRange,
    pub premium: UsdPremiumWindow,
}

#[derive(Debug, Serialize)]
pub struct RangeValues {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Serialize)]
pub struct AbsoluteRange {
    pub max: f64, // For perp imbalance, we only need the max absolute value
}

#[derive(Debug, Serialize)]
pub struct UsdPremiumWindow {
    pub window_minutes: usize,
    pub minimum_samples: usize,
}

/// Event-driven message types for efficient broadcasting
#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum WebSocketMessage {
    /// Sent on every trade - contains OHLCV + tape speed (raw values only)
    #[serde(rename = "candle")]
    CandleUpdate {
        time: u64,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
        tape_speed: u64, // Raw trade count
    },

    /// Sent when open interest changes (raw value only)
    #[serde(rename = "oi")]
    OpenInterestUpdate {
        time: u64,
        value: f64, // Actual BTC value
    },

    /// Sent for a synchronized Binance BTCUSDT-perpetual/Bitstamp BTC/USD observation.
    #[serde(rename = "premium")]
    PremiumUpdate {
        time: u64,
        basis_bps: f64,
        normalized_score: f64,
        perp_price: f64,
        usd_spot_price: f64,
    },

    /// Cumulative signed spot-trade pressure in quote currency.
    #[serde(rename = "spot_pressure")]
    SpotPressureUpdate {
        time: u64,
        value: f64,
        volatility_k: f64,
        mid_price: f64,
    },

    /// Notional-weighted depth balance inside the configured band around mid.
    #[serde(rename = "book_balance")]
    BookBalanceUpdate {
        time: u64,
        balance_pct: f64,
        total_bid_value: f64,
        total_ask_value: f64,
        mid_price: f64,
    },

    /// Cumulative signed forced-order notional from the futures feed.
    #[serde(rename = "liquidation_delta")]
    LiquidationDeltaUpdate {
        time: u64,
        cumulative_delta: f64,
        buy_liquidations: f64,
        sell_liquidations: f64,
        last_delta: f64,
    },

    /// Sent when tape speed changes (on every perp trade)
    #[serde(rename = "tape_speed")]
    TapeSpeedUpdate {
        time: u64,
        value: u64, // Raw trade count
    },

    /// Sent when the continuous perp/spot reversal confidence changes.
    #[serde(rename = "imbalance")]
    ImbalanceUpdate {
        time: u64,
        value: f64,            // Raw fast-window opposing-flow state
        normalized_score: f64, // Continuous signed reversal confidence in [-1, 1]
        perp_delta: f64,       // Current candle perp volume delta
        spot_delta: f64,       // Current candle spot volume delta
    },

    /// Sent when deviation bands update (on candle close)
    #[serde(rename = "bands")]
    BandsUpdate {
        time: u64,
        vwap: f64,
        std: f64,
        outer_upper: f64,
        outer_lower: f64,
        inner_upper: f64,
        inner_lower: f64,
    },

    /// Exact locally observed BTCUSDT perpetual-futures volume at price.
    #[serde(rename = "volume_profile")]
    VolumeProfileUpdate {
        #[serde(flatten)]
        profile: VolumeProfileSnapshot,
    },

    #[serde(rename = "system")]
    SystemEvent {
        event: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        details: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<JsonValue>,
    },
}

pub const WS_SCHEMA_VERSION: u16 = 7;

#[derive(Serialize)]
struct VersionedMessage<'a> {
    schema_version: u16,
    #[serde(flatten)]
    message: &'a WebSocketMessage,
}

impl WebSocketMessage {
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string(&VersionedMessage {
            schema_version: WS_SCHEMA_VERSION,
            message: self,
        })
    }

    #[cfg(test)]
    fn to_value(&self) -> serde_json::Result<serde_json::Value> {
        serde_json::to_value(VersionedMessage {
            schema_version: WS_SCHEMA_VERSION,
            message: self,
        })
    }
}

#[derive(Clone)]
pub struct AppState {
    pub symbol: String,
    pub builder: Arc<Mutex<EnhancedCandlestickBuilder>>,
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
    pub relative_tx: broadcast::Sender<String>,
    pub volume_profile: Arc<Mutex<VolumeProfile>>,
    pub shutdown_rx: watch::Receiver<bool>,
    pub max_lag_events: u32,
}

const CLIENT_SEND_TIMEOUT_MS: u64 = 500;

/// Runs the WebSocket server that broadcasts data to frontend clients.
///
/// # Architecture
/// - Maintains two broadcast channels: one for live data, one for relative updates
/// - Sends historical data (deduplicated candles) to newly connected clients
/// - Broadcasts latest data every 20ms to all connected clients
/// - Handles automatic reconnection and client disconnection
pub async fn run_ws_server(state: AppState, host: String, port: u16, tls: Option<TlsPaths>) {
    // No polling timer - we'll broadcast immediately when data arrives

    let app = Router::new()
        .route("/ws", get(handle_ws))
        .with_state(state.clone());

    let addr: std::net::SocketAddr = format!("{}:{}", host, port)
        .parse()
        .expect("Invalid WebSocket bind address");

    let mut shutdown_rx = state.shutdown_rx.clone();
    let shutdown_signal = async move {
        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            if shutdown_rx.changed().await.is_err() {
                break;
            }
        }
    };

    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    drop(tokio::spawn(async move {
        shutdown_signal.await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    }));

    match tls {
        Some(tls_paths) => {
            let config = RustlsConfig::from_pem_file(tls_paths.cert_path, tls_paths.key_path).await;
            match config {
                Ok(config) => {
                    info!("WebSocket server running at wss://{}/ws", addr);
                    axum_server::bind_rustls(addr, config)
                        .handle(handle)
                        .serve(app.into_make_service())
                        .await
                        .unwrap();
                }
                Err(err) => {
                    error!("Failed to load TLS config for WebSocket server: {}", err);
                }
            }
        }
        None => {
            info!("WebSocket server running at ws://{}/ws", addr);
            axum_server::bind(addr)
                .handle(handle)
                .serve(app.into_make_service())
                .await
                .unwrap();
        }
    }
}

async fn handle_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_connection(socket, state))
}

/// Handles individual WebSocket client connections.
///
/// # Connection Flow
/// 1. Send all historical candles (deduplicated) on initial connection
/// 2. Subscribe to both live data and relative update channels
/// 3. Forward all broadcasts to client until disconnection
///
/// # Message Types
/// - `historical`: Initial batch of unique candles from buffer
/// - `relative_update`: Bulk update of relative values when extremes change
/// - (default): Live data updates with latest TotalData
async fn handle_connection(mut socket: WebSocket, state: AppState) {
    let mut rx = state.tx.subscribe();
    let mut relative_rx = state.relative_tx.subscribe();
    let mut shutdown_rx = state.shutdown_rx.clone();
    let max_lag_events = state.max_lag_events;
    let mut lag_events = 0u32;

    let protocol = serde_json::json!({
        "schema_version": WS_SCHEMA_VERSION,
        "type": "protocol",
        "symbol": state.symbol.as_str(),
        "timestamp_unit": "milliseconds"
    });
    if socket
        .send(Message::Text(protocol.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    // Send deduplicated historical candles first
    {
        let buf = state.buffer.lock().await;

        tracing::debug!(
            capacity = buf.capacity(),
            len = buf.len(),
            "buffer state for new client"
        );
        let all_data = buf.get_all_data();
        tracing::debug!(
            total_points = all_data.len(),
            "buffer data available for new client"
        );

        let mut historical_data = buf.get_deduplicated_candles();
        for item in &mut historical_data {
            if item.candle_open_time < 1_000_000_000_000 {
                item.candle_open_time = item.candle_open_time.saturating_mul(1000);
            }
            if item.current_time < 1_000_000_000_000 {
                item.current_time = item.current_time.saturating_mul(1000);
            }
        }

        info!(
            "Sending {} unique candles to new client (from {} total points)",
            historical_data.len(),
            all_data.len()
        );

        // Create a special message type to indicate historical data batch
        #[derive(Debug, Serialize)]
        struct HistoricalPayload {
            schema_version: u16,
            r#type: String,
            data: Vec<crate::math::types::TotalData>,
            count: usize,
        }

        let historical_payload = HistoricalPayload {
            schema_version: WS_SCHEMA_VERSION,
            r#type: "historical".to_string(),
            data: historical_data.clone(),
            count: historical_data.len(),
        };

        if let Ok(json) = serde_json::to_string(&historical_payload) {
            if let Err(e) = socket.send(Message::Text(json.into())).await {
                error!("Failed to send historical data: {}", e);
            }
        }
    }

    let profile_snapshot = {
        let profile = state.volume_profile.lock().await;
        profile.snapshot()
    };
    if !profile_snapshot.bins.is_empty() {
        let message = WebSocketMessage::VolumeProfileUpdate {
            profile: profile_snapshot,
        };
        if let Ok(json) = message.to_json() {
            if socket.send(Message::Text(json.into())).await.is_err() {
                return;
            }
        }
    }

    let checkpoint = {
        let builder = state.builder.lock().await;
        builder.flow_metric_checkpoint(current_unix_time_ms())
    };
    let mut metric_snapshots = Vec::with_capacity(2);
    if let Some(time) = checkpoint.last_spot_update_ms {
        metric_snapshots.push(WebSocketMessage::SpotPressureUpdate {
            time,
            value: checkpoint.spot_pressure.cumulative_pressure,
            volatility_k: checkpoint.spot_pressure.volatility_k,
            mid_price: checkpoint.spot_pressure.mid_price,
        });
    }
    if let Some(time) = checkpoint.last_liquidation_update_ms {
        metric_snapshots.push(WebSocketMessage::LiquidationDeltaUpdate {
            time,
            cumulative_delta: checkpoint.cumulative_buy_liquidations
                - checkpoint.cumulative_sell_liquidations,
            buy_liquidations: checkpoint.cumulative_buy_liquidations,
            sell_liquidations: checkpoint.cumulative_sell_liquidations,
            last_delta: 0.0,
        });
    }
    for snapshot in metric_snapshots {
        if let Ok(json) = snapshot.to_json() {
            if socket.send(Message::Text(json.into())).await.is_err() {
                return;
            }
        }
    }

    // Then forward every broadcast (live data and relative updates)
    loop {
        tokio::select! {
            result = shutdown_rx.changed() => {
                if result.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            recv = rx.recv() => {
                match recv {
                    Ok(msg) => {
                        if send_with_timeout(&mut socket, msg, "live").await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!("Client lagged on live channel, dropping {} messages", skipped);
                        counter!(
                            "websocket_messages_dropped_total",
                            "channel" => "live".to_string(),
                            "reason" => "lagged".to_string()
                        )
                        .increment(skipped);
                        if should_disconnect_after_lag(&mut lag_events, max_lag_events) {
                            warn!("Disconnecting client after {} lag events", lag_events);
                            counter!(
                                "websocket_lag_disconnects_total",
                                "channel" => "live".to_string()
                            )
                            .increment(1);
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        info!("Live channel closed");
                        break;
                    }
                }
            }
            recv = relative_rx.recv() => {
                match recv {
                    Ok(relative_msg) => {
                        if send_with_timeout(&mut socket, relative_msg, "relative").await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!("Client lagged on relative channel, dropping {} messages", skipped);
                        counter!(
                            "websocket_messages_dropped_total",
                            "channel" => "relative".to_string(),
                            "reason" => "lagged".to_string()
                        )
                        .increment(skipped);
                        if should_disconnect_after_lag(&mut lag_events, max_lag_events) {
                            warn!("Disconnecting client after {} lag events", lag_events);
                            counter!(
                                "websocket_lag_disconnects_total",
                                "channel" => "relative".to_string()
                            )
                            .increment(1);
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        info!("Relative channel closed");
                        break;
                    }
                }
            }
        }
    }
}

fn current_unix_time_ms() -> u64 {
    u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

fn should_disconnect_after_lag(lag_events: &mut u32, max_lag_events: u32) -> bool {
    *lag_events = lag_events.saturating_add(1);
    max_lag_events > 0 && *lag_events >= max_lag_events
}

async fn send_with_timeout(
    socket: &mut WebSocket,
    message: String,
    channel: &str,
) -> Result<(), ()> {
    match tokio::time::timeout(
        Duration::from_millis(CLIENT_SEND_TIMEOUT_MS),
        socket.send(Message::Text(message.into())),
    )
    .await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => {
            tracing::debug!(
                "Client disconnected while sending {} message: {}",
                channel,
                err
            );
            Err(())
        }
        Err(_) => {
            warn!("Client send timeout on {} channel", channel);
            counter!(
                "websocket_send_timeouts_total",
                "channel" => channel.to_string()
            )
            .increment(1);
            Err(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_lag_disconnect_threshold() {
        let mut lag_events = 0u32;
        assert!(!should_disconnect_after_lag(&mut lag_events, 2));
        assert!(should_disconnect_after_lag(&mut lag_events, 2));
    }

    #[test]
    fn test_lag_disconnect_disabled() {
        let mut lag_events = 0u32;
        for _ in 0..3 {
            assert!(!should_disconnect_after_lag(&mut lag_events, 0));
        }
        assert_eq!(lag_events, 3);
    }

    #[test]
    fn test_websocket_message_snapshot() {
        let live = vec![
            WebSocketMessage::CandleUpdate {
                time: 1700000000000,
                open: 100.0,
                high: 110.0,
                low: 90.0,
                close: 105.0,
                volume: 12.5,
                tape_speed: 42,
            },
            WebSocketMessage::OpenInterestUpdate {
                time: 1700000060000,
                value: 1234.5,
            },
            WebSocketMessage::PremiumUpdate {
                time: 1700000060000,
                basis_bps: -5.25,
                normalized_score: -0.75,
                perp_price: 99.9475,
                usd_spot_price: 100.0,
            },
            WebSocketMessage::SpotPressureUpdate {
                time: 1700000060000,
                value: 250000.0,
                volatility_k: 0.75,
                mid_price: 100.5,
            },
            WebSocketMessage::BookBalanceUpdate {
                time: 1700000060000,
                balance_pct: 12.5,
                total_bid_value: 2_250_000.0,
                total_ask_value: 1_750_000.0,
                mid_price: 100.5,
            },
            WebSocketMessage::LiquidationDeltaUpdate {
                time: 1700000060000,
                cumulative_delta: -500000.0,
                buy_liquidations: 250000.0,
                sell_liquidations: 750000.0,
                last_delta: -100000.0,
            },
            WebSocketMessage::TapeSpeedUpdate {
                time: 1700000060000,
                value: 87,
            },
            WebSocketMessage::ImbalanceUpdate {
                time: 1700000060000,
                value: 12.5,
                normalized_score: 0.625,
                perp_delta: 0.5,
                spot_delta: -0.25,
            },
            WebSocketMessage::BandsUpdate {
                time: 1700000060000,
                vwap: 100.0,
                std: 8.0,
                outer_upper: 120.0,
                outer_lower: 80.0,
                inner_upper: 110.0,
                inner_lower: 90.0,
            },
            WebSocketMessage::VolumeProfileUpdate {
                profile: VolumeProfileSnapshot {
                    session_start: 1_699_999_000_000,
                    observed_from: Some(1_700_000_000_000),
                    observed_to: Some(1_700_000_060_000),
                    bin_size: 50.0,
                    value_area_pct: 70.0,
                    total_quote_volume: 3_500_000.0,
                    point_of_control: Some(100_025.0),
                    value_area_low: Some(99_900.0),
                    value_area_high: Some(100_200.0),
                    source: "binance_btcusdt_perpetual_trades".to_string(),
                    coverage: "locally_observed".to_string(),
                    bins: vec![crate::math::volume_profile::VolumeProfileBin {
                        price: 100_025.0,
                        quote_volume: 3_500_000.0,
                        in_value_area: true,
                    }],
                },
            },
            WebSocketMessage::SystemEvent {
                event: "daily_backfill".to_string(),
                status: "starting".to_string(),
                details: Some("Reconciling 2024-01-15".to_string()),
                data: Some(serde_json::json!({ "day": "2024-01-15" })),
            },
        ];

        let relative = RelativeRangesPayload {
            schema_version: WS_SCHEMA_VERSION,
            r#type: "relative_ranges".to_string(),
            ranges: RelativeRanges {
                tape_speed: RangeValues {
                    min: 1.0,
                    max: 100.0,
                },
                open_interest: RangeValues {
                    min: 900.0,
                    max: 1500.0,
                },
                perp_imbalance: AbsoluteRange { max: 1.0 },
                premium: UsdPremiumWindow {
                    window_minutes: 7200,
                    minimum_samples: 20,
                },
            },
        };

        let live_values: Vec<serde_json::Value> = live
            .into_iter()
            .map(|msg| msg.to_value().unwrap())
            .collect();
        let snapshot = serde_json::json!({
            "live": live_values,
            "relative": serde_json::to_value(relative).unwrap()
        });

        let fixture_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ws_messages_snapshot.json");
        let expected_raw = std::fs::read_to_string(fixture_path).unwrap();
        let expected: serde_json::Value = serde_json::from_str(&expected_raw).unwrap();

        assert_eq!(snapshot, expected);
    }
}
