use crate::config::TlsPaths;
use crate::math::rolling_week::RollingWeeklyData;
#[cfg(feature = "quant-lab")]
use crate::math::tpo::CompactTpoProfile;
#[cfg(feature = "quant-lab")]
use crate::math::volume_profile::CompactVolumeProfile;
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    extract::State,
    response::IntoResponse,
    routing::get,
    Router,
};
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::time::Duration;
use std::sync::Arc;
use metrics::counter;
use tokio::sync::{broadcast, watch, Mutex};
use tracing::{error, info, warn};

/// Payload for relative value range updates.
/// Sent when min/max extremes change, containing only the new ranges for frontend to calculate relative values.
#[derive(Debug, Serialize)]
pub struct RelativeRangesPayload {
    pub r#type: String,
    pub ranges: RelativeRanges,
}

#[derive(Debug, Serialize)]
pub struct RelativeRanges {
    pub tape_speed: RangeValues,
    pub open_interest: RangeValues,
    pub perp_imbalance: AbsoluteRange,
    pub premium: RangeValues,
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

    /// Sent when premium changes (raw value only)
    #[serde(rename = "premium")]
    PremiumUpdate {
        time: u64,
        value: f64, // Actual premium ratio
    },

    /// Sent when tape speed changes (on every perp trade)
    #[serde(rename = "tape_speed")]
    TapeSpeedUpdate {
        time: u64,
        value: u64, // Raw trade count
    },

    /// Sent when perp imbalance changes (raw values only)
    #[serde(rename = "imbalance")]
    ImbalanceUpdate {
        time: u64,
        value: f64,      // Actual imbalance value
        perp_delta: f64, // Current candle perp volume delta
        spot_delta: f64, // Current candle spot volume delta
    },

    /// Sent when deviation bands update (on candle close)
    #[serde(rename = "bands")]
    BandsUpdate {
        time: u64,
        vwap: f64,
        outer_upper: f64,
        outer_lower: f64,
        inner_upper: f64,
        inner_lower: f64,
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

    #[cfg(feature = "quant-lab")]
    #[serde(rename = "tpo")]
    TpoUpdate {
        time: u64,
        poc: f64,             // Point of Control
        value_area_high: f64, // Value Area High
        value_area_low: f64,  // Value Area Low
        ib_high: f64,         // Initial Balance High
        ib_low: f64,          // Initial Balance Low
        period: char,         // Current period letter (A-Z)
        total_tpos: u32,      // Total TPO count
    },

    #[cfg(feature = "quant-lab")]
    #[serde(rename = "volume_profile")]
    VolumeProfileUpdate {
        time: u64,
        poc: f64, // Volume Point of Control
        value_area_high: f64,
        value_area_low: f64,
        total_volume: f64,
        delta: f64,    // Total buy - sell volume
        hvn: Vec<f64>, // High Volume Nodes
        lvn: Vec<f64>, // Low Volume Nodes
    },

    #[cfg(feature = "quant-lab")]
    #[serde(rename = "tpo_full")]
    TpoFullProfile {
        time: u64,
        session_start: u64,
        profile: CompactTpoProfile,
    },

    #[cfg(feature = "quant-lab")]
    #[serde(rename = "volume_profile_full")]
    VolumeProfileFull {
        time: u64,
        period_start: u64,
        profile: CompactVolumeProfile,
    },

    #[cfg(feature = "quant-lab")]
    #[serde(rename = "stochastic")]
    StochasticUpdate {
        model: String,
        current_price: f64,
        drift: f64,
        volatility: f64,
        jump_intensity: f64,
        jump_size: f64,
        mean_level: f64,
        reversion_speed: f64,
        paths: Vec<crate::math::stochastic::PricePath>,
        confidence_bands: crate::math::stochastic::ConfidenceBands,
        probabilities: crate::math::stochastic::ProbabilityDistribution,
    },
}

#[derive(Clone)]
pub struct AppState {
    pub buffer: Arc<Mutex<RollingWeeklyData>>,
    pub tx: broadcast::Sender<String>,
    pub relative_tx: broadcast::Sender<String>,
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

    let app = Router::new().route("/ws", get(handle_ws)).with_state(state.clone());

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
    let _ = tokio::spawn(async move {
        shutdown_signal.await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    });

    match tls {
        Some(tls_paths) => {
            let config =
                RustlsConfig::from_pem_file(tls_paths.cert_path, tls_paths.key_path).await;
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

    // Send deduplicated historical candles first
    {
        let buf = state.buffer.lock().await;

        // Debug: Check buffer state
        println!("Buffer stats: size={}, len={}", buf.capacity(), buf.len());
        let all_data = buf.get_all_data();
        println!("Total data points in buffer: {}", all_data.len());

        let historical_data = buf.get_deduplicated_candles();

        info!(
            "Sending {} unique candles to new client (from {} total points)",
            historical_data.len(),
            all_data.len()
        );

        // Create a special message type to indicate historical data batch
        #[derive(Debug, Serialize)]
        struct HistoricalPayload {
            r#type: String,
            data: Vec<crate::math::types::TotalData>,
            count: usize,
        }

        let historical_payload = HistoricalPayload {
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
            info!("Client disconnected while sending {} message: {}", channel, err);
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
    use std::time::Instant;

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
                value: 0.99,
            },
            WebSocketMessage::TapeSpeedUpdate {
                time: 1700000060000,
                value: 87,
            },
            WebSocketMessage::ImbalanceUpdate {
                time: 1700000060000,
                value: 1.25,
                perp_delta: 0.5,
                spot_delta: -0.25,
            },
            WebSocketMessage::BandsUpdate {
                time: 1700000060000,
                vwap: 100.0,
                outer_upper: 120.0,
                outer_lower: 80.0,
                inner_upper: 110.0,
                inner_lower: 90.0,
            },
            WebSocketMessage::SystemEvent {
                event: "daily_backfill".to_string(),
                status: "starting".to_string(),
                details: Some("Reconciling 2024-01-15".to_string()),
                data: Some(serde_json::json!({ "day": "2024-01-15" })),
            },
        ];

        let relative = RelativeRangesPayload {
            r#type: "relative_ranges".to_string(),
            ranges: RelativeRanges {
                tape_speed: RangeValues { min: 1.0, max: 100.0 },
                open_interest: RangeValues {
                    min: 900.0,
                    max: 1500.0,
                },
                perp_imbalance: AbsoluteRange { max: 2.5 },
                premium: RangeValues { min: 0.95, max: 1.05 },
            },
        };

        let live_values: Vec<serde_json::Value> = live
            .into_iter()
            .map(|msg| serde_json::to_value(msg).unwrap())
            .collect();
        let snapshot = serde_json::json!({
            "live": live_values,
            "relative": serde_json::to_value(relative).unwrap()
        });

        let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ws_messages_snapshot.json");
        let expected_raw = std::fs::read_to_string(fixture_path).unwrap();
        let expected: serde_json::Value = serde_json::from_str(&expected_raw).unwrap();

        assert_eq!(snapshot, expected);
    }

    #[test]
    #[ignore]
    fn perf_websocket_serialization() {
        let msg = WebSocketMessage::CandleUpdate {
            time: 1700000000000,
            open: 100.0,
            high: 110.0,
            low: 90.0,
            close: 105.0,
            volume: 12.5,
            tape_speed: 42,
        };

        let iterations = 100_000;
        let start = Instant::now();
        for _ in 0..iterations {
            let _ = serde_json::to_string(&msg).unwrap();
        }
        let elapsed = start.elapsed();
        println!(
            "Serialized {} messages in {:?} ({:.2} msg/s)",
            iterations,
            elapsed,
            iterations as f64 / elapsed.as_secs_f64()
        );
    }
}
