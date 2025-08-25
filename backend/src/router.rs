use axum::{
    extract::{Path, Query},
    response::Json,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};

use crate::{storage::StoredTrade, websocket::binance::STORAGE};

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
}

async fn get_status() -> Json<StatusResponse> {
    let storage = STORAGE.lock().await;
    let trades = storage.load_today_data().unwrap_or_default();
    
    let latest_trade_time = trades.last().map(|t| t.datetime.clone());
    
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
    trades.iter()
        .map(|t| serde_json::to_string(t).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}