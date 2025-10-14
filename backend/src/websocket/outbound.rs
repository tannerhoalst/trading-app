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
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex};
use tracing::{error, info};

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
}

/// Runs the WebSocket server that broadcasts data to frontend clients.
///
/// # Architecture
/// - Maintains two broadcast channels: one for live data, one for relative updates
/// - Sends historical data (deduplicated candles) to newly connected clients
/// - Broadcasts latest data every 20ms to all connected clients
/// - Handles automatic reconnection and client disconnection
pub async fn run_ws_server(state: AppState, host: String, port: u16) {
    // No polling timer - we'll broadcast immediately when data arrives

    let app = Router::new().route("/ws", get(handle_ws)).with_state(state);

    // Listen on all interfaces for network access
    let bind: SocketAddr = format!("{}:{}", host, port)
        .parse()
        .expect("Invalid WebSocket bind address");

    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .expect("Failed to bind WebSocket server");
    let actual_addr = listener
        .local_addr()
        .expect("Failed to read WebSocket listener address");

    info!("WebSocket server running at ws://{}/ws", actual_addr);

    axum::serve(listener, app.into_make_service())
        .await
        .unwrap();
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

    // Send deduplicated historical candles first
    {
        let buf = state.buffer.lock().await;

        // Debug: Check buffer state
        println!("Buffer stats: size={}, len={}", buf.data.len(), buf.len);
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
            Ok(msg) = rx.recv() => {
                if socket.send(Message::Text(msg.into())).await.is_err() {
                    info!("Client disconnected");
                    break;
                }
            }
            Ok(relative_msg) = relative_rx.recv() => {
                if socket.send(Message::Text(relative_msg.into())).await.is_err() {
                    info!("Client disconnected");
                    break;
                }
            }
        }
    }
}
