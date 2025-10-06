use axum::{
    extract::{Path, Query, State},
    response::Json,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

use crate::{
    metrics::MetricsCollector,
    storage::{DataStorage, StoredTrade},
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
    pub storage: Arc<Mutex<DataStorage>>,
    pub metrics: Option<Arc<MetricsCollector>>,
}

impl ApiState {
    fn record_metric(&self, endpoint: &str, method: &str, duration_ms: f64, status: u16) {
        if let Some(metrics) = &self.metrics {
            metrics.record_api_request(endpoint, method, duration_ms, status);
        }
    }
}

pub fn create_api_router_with_metrics(
    metrics: Arc<MetricsCollector>,
    storage: Arc<Mutex<DataStorage>>,
) -> Router {
    Router::new()
        .route("/status", get(get_status))
        .route("/trades/today", get(get_today_trades))
        .route("/trades/date/{date}", get(get_trades_by_date))
        .route("/trades/range", get(get_trades_range))
        .route("/trades/export", get(export_trades))
        .with_state(ApiState {
            storage,
            metrics: Some(metrics),
        })
}

async fn get_status(State(state): State<ApiState>) -> Json<StatusResponse> {
    let start = Instant::now();
    let trades = {
        let storage = state.storage.lock().await;
        storage.load_today_data().unwrap_or_default()
    };

    let latest_trade_time = trades.last().map(|t| t.datetime());

    state.record_metric(
        "/api/status",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Json(StatusResponse {
        status: "running".to_string(),
        uptime_seconds: 0,
        total_trades_today: trades.len(),
        latest_trade_time,
    })
}

async fn get_today_trades(State(state): State<ApiState>) -> Json<DataResponse> {
    let start = Instant::now();
    let trades = {
        let storage = state.storage.lock().await;
        storage.load_today_data().unwrap_or_default()
    };
    let count = trades.len();

    state.record_metric(
        "/api/trades/today",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Json(DataResponse {
        trades,
        count,
        date_range: chrono::Utc::now().format("%Y-%m-%d").to_string(),
    })
}

async fn get_trades_by_date(
    Path(date): Path<String>,
    State(state): State<ApiState>,
) -> Json<DataResponse> {
    let start = Instant::now();
    let trades = {
        let storage = state.storage.lock().await;
        storage.load_date_range(&date, &date).unwrap_or_default()
    };
    let count = trades.len();

    state.record_metric(
        "/api/trades/date",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Json(DataResponse {
        trades,
        count,
        date_range: date,
    })
}

async fn get_trades_range(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> Json<DataResponse> {
    let start_time = Instant::now();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = {
        let storage = state.storage.lock().await;
        storage.load_date_range(start, end).unwrap_or_default()
    };
    let count = trades.len();

    state.record_metric(
        "/api/trades/range",
        "GET",
        start_time.elapsed().as_millis() as f64,
        200,
    );

    Json(DataResponse {
        trades,
        count,
        date_range: format!("{} to {}", start, end),
    })
}

async fn export_trades(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> String {
    let start_time = Instant::now();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);

    let trades = {
        let storage = state.storage.lock().await;
        storage.load_date_range(start, end).unwrap_or_default()
    };

    state.record_metric(
        "/api/trades/export",
        "GET",
        start_time.elapsed().as_millis() as f64,
        200,
    );

    trades
        .iter()
        .map(|t| serde_json::to_string(t).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}
