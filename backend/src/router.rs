use axum::{
    extract::{Path, Query, State},
    response::Json,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;

use crate::{
    circuit_breaker::CircuitBreaker,
    metrics::MetricsCollector,
    storage::StoredTrade,
    websocket::binance::{BUILDER, STORAGE},
};

#[derive(Deserialize)]
struct DateRangeQuery {
    start: Option<String>,
    end: Option<String>,
}

#[derive(Serialize)]
struct DataResponse {
    trades: Vec<StoredTrade>,
    count: usize,
    date_range: String,
}

#[derive(Serialize)]
struct StatusResponse {
    status: String,
    uptime_seconds: u64,
    total_trades_today: usize,
    latest_trade_time: Option<String>,
}

#[derive(Clone)]
pub struct ApiState {
    pub metrics: Arc<MetricsCollector>,
    #[allow(dead_code)]
    pub circuit_breaker: Arc<CircuitBreaker>,
}

pub fn create_api_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/status", get(get_status))
        .route("/api/trades/today", get(get_today_trades))
        .route("/api/trades/date/{date}", get(get_trades_by_date))
        .route("/api/trades/range", get(get_trades_range))
        .route("/api/trades/export", get(export_trades))
        // Volume profile routes temporarily disabled
        // .route("/api/volume/delta-profile", get(get_delta_profile))
        // .route("/api/volume/cumulative-delta", get(get_cumulative_delta))
}

pub fn create_api_router_with_metrics(
    metrics: Arc<MetricsCollector>,
    circuit_breaker: Arc<CircuitBreaker>,
) -> Router {
    let state = ApiState {
        metrics,
        circuit_breaker,
    };
    
    Router::new()
        .route("/status", get(get_status_with_metrics))
        .route("/trades/today", get(get_today_trades_with_metrics))
        .route("/trades/date/{date}", get(get_trades_by_date_with_metrics))
        .route("/trades/range", get(get_trades_range_with_metrics))
        .route("/trades/export", get(export_trades_with_metrics))
        // Volume profile routes temporarily disabled
        // .route("/volume/delta-profile", get(get_delta_profile_with_metrics))
        // .route("/volume/cumulative-delta", get(get_cumulative_delta_with_metrics))
        .with_state(state)
}

async fn get_status() -> Json<StatusResponse> {
    let storage = STORAGE.lock().await;
    let trades = storage.load_today_data().unwrap_or_default();

    let latest_trade_time = trades.last().map(|t| t.datetime());

    Json(StatusResponse {
        status: "ok".to_string(),
        uptime_seconds: 0,
        total_trades_today: trades.len(),
        latest_trade_time,
    })
}

async fn get_status_with_metrics(State(state): State<ApiState>) -> Json<StatusResponse> {
    let start = Instant::now();
    
    let storage = STORAGE.lock().await;
    let trades = storage.load_today_data().unwrap_or_default();
    let latest_trade_time = trades.last().map(|t| t.datetime());
    
    let duration_ms = start.elapsed().as_millis() as f64;
    state.metrics.record_api_request("/api/status", "GET", duration_ms, 200);
    
    Json(StatusResponse {
        status: "running".to_string(),
        uptime_seconds: 0, // You could track this separately
        total_trades_today: trades.len(),
        latest_trade_time,
    })
}

async fn get_today_trades() -> Json<DataResponse> {
    let storage = STORAGE.lock().await;
    let trades = storage.load_today_data().unwrap_or_default();
    let count = trades.len();

    Json(DataResponse {
        trades,
        count,
        date_range: chrono::Utc::now().format("%Y-%m-%d").to_string(),
    })
}

async fn get_trades_by_date(Path(date): Path<String>) -> Json<DataResponse> {
    let storage = STORAGE.lock().await;
    let trades = storage.load_date_range(&date, &date).unwrap_or_default();
    let count = trades.len();

    Json(DataResponse {
        trades,
        count,
        date_range: date,
    })
}

async fn get_trades_range(Query(params): Query<DateRangeQuery>) -> Json<DataResponse> {
    let storage = STORAGE.lock().await;

    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = storage.load_date_range(start, end).unwrap_or_default();
    let count = trades.len();

    Json(DataResponse {
        trades,
        count,
        date_range: format!("{} to {}", start, end),
    })
}

async fn export_trades(Query(params): Query<DateRangeQuery>) -> String {
    let storage = STORAGE.lock().await;

    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = storage.load_date_range(start, end).unwrap_or_default();

    // Return as JSONL format for easy processing
    trades
        .iter()
        .map(|t| serde_json::to_string(t).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

// Metrics-enabled versions of the handlers
async fn get_today_trades_with_metrics(State(state): State<ApiState>) -> Json<DataResponse> {
    let start = Instant::now();
    
    let storage = STORAGE.lock().await;
    let trades = storage.load_today_data().unwrap_or_default();
    let count = trades.len();
    
    let duration_ms = start.elapsed().as_millis() as f64;
    state.metrics.record_api_request("/api/trades/today", "GET", duration_ms, 200);

    Json(DataResponse {
        trades,
        count,
        date_range: chrono::Utc::now().format("%Y-%m-%d").to_string(),
    })
}

async fn get_trades_by_date_with_metrics(
    Path(date): Path<String>,
    State(state): State<ApiState>,
) -> Json<DataResponse> {
    let start = Instant::now();
    
    let storage = STORAGE.lock().await;
    let trades = storage.load_date_range(&date, &date).unwrap_or_default();
    let count = trades.len();
    
    let duration_ms = start.elapsed().as_millis() as f64;
    state.metrics.record_api_request("/api/trades/date", "GET", duration_ms, 200);

    Json(DataResponse {
        trades,
        count,
        date_range: date,
    })
}

async fn get_trades_range_with_metrics(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> Json<DataResponse> {
    let start_time = Instant::now();
    
    let storage = STORAGE.lock().await;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = storage.load_date_range(start, end).unwrap_or_default();
    let count = trades.len();
    
    let duration_ms = start_time.elapsed().as_millis() as f64;
    state.metrics.record_api_request("/api/trades/range", "GET", duration_ms, 200);

    Json(DataResponse {
        trades,
        count,
        date_range: format!("{} to {}", start, end),
    })
}

async fn export_trades_with_metrics(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> String {
    let start_time = Instant::now();
    
    let storage = STORAGE.lock().await;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = storage.load_date_range(start, end).unwrap_or_default();
    
    let duration_ms = start_time.elapsed().as_millis() as f64;
    state.metrics.record_api_request("/api/trades/export", "GET", duration_ms, 200);

    // Return as JSONL format for easy processing
    trades
        .iter()
        .map(|t| serde_json::to_string(t).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

// Volume profile functions temporarily disabled
// async fn get_delta_profile() -> Json<Vec<(f64, f64)>> {
//     let builder = BUILDER.lock().await;
//     let volume_manager = builder.get_volume_manager();
//     let session_profile = volume_manager.session_profile.read();
//     Json(session_profile.get_delta_profile())
// }

// async fn get_cumulative_delta() -> Json<Vec<(f64, f64)>> {
//     let builder = BUILDER.lock().await;
//     let volume_manager = builder.get_volume_manager();
//     let session_profile = volume_manager.session_profile.read();
//     Json(session_profile.get_cumulative_delta())
// }

// async fn get_delta_profile_with_metrics(State(state): State<ApiState>) -> Json<Vec<(f64, f64)>> {
//     let start = Instant::now();
//     
//     let builder = BUILDER.lock().await;
//     let volume_manager = builder.get_volume_manager();
//     let session_profile = volume_manager.session_profile.read();
//     let delta_profile = session_profile.get_delta_profile();
//     
//     let duration_ms = start.elapsed().as_millis() as f64;
//     state.metrics.record_api_request("/api/volume/delta-profile", "GET", duration_ms, 200);
//     
//     Json(delta_profile)
// }

// async fn get_cumulative_delta_with_metrics(State(state): State<ApiState>) -> Json<Vec<(f64, f64)>> {
//     let start = Instant::now();
//     
//     let builder = BUILDER.lock().await;
//     let volume_manager = builder.get_volume_manager();
//     let session_profile = volume_manager.session_profile.read();
//     let cumulative_delta = session_profile.get_cumulative_delta();
//     
//     let duration_ms = start.elapsed().as_millis() as f64;
//     state.metrics.record_api_request("/api/volume/cumulative-delta", "GET", duration_ms, 200);
//     
//     Json(cumulative_delta)
// }

