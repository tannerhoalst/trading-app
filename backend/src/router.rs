use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Json,
    routing::get,
    Router,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

use crate::{
    error::TradingError,
    metrics::MetricsCollector,
    storage::{DataStorage, StoredTrade},
};

const DEFAULT_LIMIT: usize = 1000;
const MAX_LIMIT: usize = 10_000;
const MAX_WINDOW: usize = 100_000;
const MAX_RANGE_DAYS: i64 = 31;

#[derive(Deserialize)]
struct DateRangeQuery {
    start: Option<String>,
    end: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    cursor: Option<String>,
    max_window: Option<usize>,
    include_total: Option<bool>,
}

#[derive(Deserialize)]
struct PaginationQuery {
    limit: Option<usize>,
    offset: Option<usize>,
    cursor: Option<String>,
    max_window: Option<usize>,
    include_total: Option<bool>,
}

#[derive(Serialize)]
struct DataResponse {
    trades: Vec<StoredTrade>,
    count: usize,
    date_range: String,
    limit: usize,
    offset: usize,
    cursor: usize,
    max_window: usize,
    total_available: usize,
    total_complete: bool,
    next_offset: Option<usize>,
    next_cursor: Option<usize>,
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

async fn storage_read<R, F>(storage: Arc<Mutex<DataStorage>>, f: F) -> Result<R, TradingError>
where
    F: FnOnce(&DataStorage) -> Result<R, TradingError> + Send + 'static,
    R: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let storage = storage.blocking_lock();
        f(&storage)
    })
    .await
    .map_err(|e| TradingError::SystemError(format!("storage read task failed: {}", e)))?
}

#[derive(Serialize)]
struct ApiError {
    error: String,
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

async fn get_status(
    State(state): State<ApiState>,
) -> Result<Json<StatusResponse>, (StatusCode, Json<ApiError>)> {
    let start = Instant::now();
    let trades =
        match storage_read(state.storage.clone(), |storage| storage.load_today_data()).await {
            Ok(trades) => trades,
            Err(err) => {
                let response = storage_error_response(err);
                state.record_metric(
                    "/api/status",
                    "GET",
                    start.elapsed().as_millis() as f64,
                    response.0.as_u16(),
                );
                return Err(response);
            }
        };

    let latest_trade_time = trades.last().map(|t| t.datetime());
    let uptime_seconds = state
        .metrics
        .as_ref()
        .map_or(0, |metrics| metrics.uptime_seconds());

    state.record_metric(
        "/api/status",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Ok(Json(StatusResponse {
        status: "running".to_string(),
        uptime_seconds,
        total_trades_today: trades.len(),
        latest_trade_time,
    }))
}

async fn get_today_trades(
    Query(params): Query<PaginationQuery>,
    State(state): State<ApiState>,
) -> Result<Json<DataResponse>, (StatusCode, Json<ApiError>)> {
    let start = Instant::now();
    let (limit, cursor, max_window) = match parse_pagination(
        params.limit,
        params.offset,
        params.cursor,
        params.max_window,
    ) {
        Ok(values) => values,
        Err(response) => {
            state.record_metric(
                "/api/trades/today",
                "GET",
                start.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };
    let include_total = parse_include_total(params.include_total);

    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let date = today.clone();
    let result = storage_read(state.storage.clone(), move |storage| {
        storage.load_date_range_paginated(&date, &date, cursor, limit, include_total)
    })
    .await;

    let (trades, total_available, total_complete) = match result {
        Ok(result) => (result.trades, result.total_available, result.total_complete),
        Err(err) => {
            let response = storage_error_response(err);
            state.record_metric(
                "/api/trades/today",
                "GET",
                start.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };

    if total_complete && total_available > 0 && cursor > total_available {
        let response = (
            StatusCode::RANGE_NOT_SATISFIABLE,
            Json(ApiError {
                error: "cursor exceeds available trades".to_string(),
            }),
        );
        state.record_metric(
            "/api/trades/today",
            "GET",
            start.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    let count = trades.len();
    let next_cursor = if total_complete {
        let next = cursor + count;
        if next < total_available && next < max_window {
            Some(next)
        } else {
            None
        }
    } else if count == limit {
        let next = cursor + count;
        if next < max_window {
            Some(next)
        } else {
            None
        }
    } else {
        None
    };
    let next_offset = next_cursor;

    state.record_metric(
        "/api/trades/today",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Ok(Json(DataResponse {
        trades,
        count,
        date_range: chrono::Utc::now().format("%Y-%m-%d").to_string(),
        limit,
        offset: cursor,
        cursor,
        max_window,
        total_available,
        total_complete,
        next_offset,
        next_cursor,
    }))
}

async fn get_trades_by_date(
    Path(date): Path<String>,
    Query(params): Query<PaginationQuery>,
    State(state): State<ApiState>,
) -> Result<Json<DataResponse>, (StatusCode, Json<ApiError>)> {
    let start = Instant::now();
    if let Err(response) = parse_date(&date) {
        state.record_metric(
            "/api/trades/date",
            "GET",
            start.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }
    let (limit, cursor, max_window) = match parse_pagination(
        params.limit,
        params.offset,
        params.cursor,
        params.max_window,
    ) {
        Ok(values) => values,
        Err(response) => {
            state.record_metric(
                "/api/trades/date",
                "GET",
                start.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };
    let include_total = parse_include_total(params.include_total);

    let date_key = date.clone();
    let result = storage_read(state.storage.clone(), move |storage| {
        storage.load_date_range_paginated(&date_key, &date_key, cursor, limit, include_total)
    })
    .await;
    let (trades, total_available, total_complete) = match result {
        Ok(result) => (result.trades, result.total_available, result.total_complete),
        Err(err) => {
            let response = storage_error_response(err);
            state.record_metric(
                "/api/trades/date",
                "GET",
                start.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };

    if total_complete && total_available > 0 && cursor > total_available {
        let response = (
            StatusCode::RANGE_NOT_SATISFIABLE,
            Json(ApiError {
                error: "cursor exceeds available trades".to_string(),
            }),
        );
        state.record_metric(
            "/api/trades/date",
            "GET",
            start.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    let count = trades.len();
    let next_cursor = if total_complete {
        let next = cursor + count;
        if next < total_available && next < max_window {
            Some(next)
        } else {
            None
        }
    } else if count == limit {
        let next = cursor + count;
        if next < max_window {
            Some(next)
        } else {
            None
        }
    } else {
        None
    };
    let next_offset = next_cursor;

    state.record_metric(
        "/api/trades/date",
        "GET",
        start.elapsed().as_millis() as f64,
        200,
    );

    Ok(Json(DataResponse {
        trades,
        count,
        date_range: date,
        limit,
        offset: cursor,
        cursor,
        max_window,
        total_available,
        total_complete,
        next_offset,
        next_cursor,
    }))
}

async fn get_trades_range(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> Result<Json<DataResponse>, (StatusCode, Json<ApiError>)> {
    let start_time = Instant::now();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);
    if let Err(response) = validate_date_range(start, end) {
        state.record_metric(
            "/api/trades/range",
            "GET",
            start_time.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    let (limit, cursor, max_window) = match parse_pagination(
        params.limit,
        params.offset,
        params.cursor,
        params.max_window,
    ) {
        Ok(values) => values,
        Err(response) => {
            state.record_metric(
                "/api/trades/range",
                "GET",
                start_time.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };
    let include_total = parse_include_total(params.include_total);

    let start_key = start.to_string();
    let end_key = end.to_string();
    let result = storage_read(state.storage.clone(), move |storage| {
        storage.load_date_range_paginated(&start_key, &end_key, cursor, limit, include_total)
    })
    .await;
    let (trades, total_available, total_complete) = match result {
        Ok(result) => (result.trades, result.total_available, result.total_complete),
        Err(err) => {
            let response = storage_error_response(err);
            state.record_metric(
                "/api/trades/range",
                "GET",
                start_time.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };

    if total_complete && total_available > 0 && cursor > total_available {
        let response = (
            StatusCode::RANGE_NOT_SATISFIABLE,
            Json(ApiError {
                error: "cursor exceeds available trades".to_string(),
            }),
        );
        state.record_metric(
            "/api/trades/range",
            "GET",
            start_time.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    let count = trades.len();
    let next_cursor = if total_complete {
        let next = cursor + count;
        if next < total_available && next < max_window {
            Some(next)
        } else {
            None
        }
    } else if count == limit {
        let next = cursor + count;
        if next < max_window {
            Some(next)
        } else {
            None
        }
    } else {
        None
    };
    let next_offset = next_cursor;

    state.record_metric(
        "/api/trades/range",
        "GET",
        start_time.elapsed().as_millis() as f64,
        200,
    );

    Ok(Json(DataResponse {
        trades,
        count,
        date_range: format!("{} to {}", start, end),
        limit,
        offset: cursor,
        cursor,
        max_window,
        total_available,
        total_complete,
        next_offset,
        next_cursor,
    }))
}

async fn export_trades(
    Query(params): Query<DateRangeQuery>,
    State(state): State<ApiState>,
) -> Result<String, (StatusCode, Json<ApiError>)> {
    let start_time = Instant::now();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let start = params.start.as_deref().unwrap_or(&today);
    let end = params.end.as_deref().unwrap_or(&today);
    if let Err(response) = validate_date_range(start, end) {
        state.record_metric(
            "/api/trades/export",
            "GET",
            start_time.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    let (limit, cursor, _max_window) = match parse_pagination(
        params.limit,
        params.offset,
        params.cursor,
        params.max_window,
    ) {
        Ok(values) => values,
        Err(response) => {
            state.record_metric(
                "/api/trades/export",
                "GET",
                start_time.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };
    let include_total = parse_include_total(params.include_total);
    let start_key = start.to_string();
    let end_key = end.to_string();
    let result = storage_read(state.storage.clone(), move |storage| {
        storage.load_date_range_paginated(&start_key, &end_key, cursor, limit, include_total)
    })
    .await;
    let (trades, total_available, total_complete) = match result {
        Ok(result) => (result.trades, result.total_available, result.total_complete),
        Err(err) => {
            let response = storage_error_response(err);
            state.record_metric(
                "/api/trades/export",
                "GET",
                start_time.elapsed().as_millis() as f64,
                response.0.as_u16(),
            );
            return Err(response);
        }
    };

    if total_complete && total_available > 0 && cursor > total_available {
        let response = (
            StatusCode::RANGE_NOT_SATISFIABLE,
            Json(ApiError {
                error: "cursor exceeds available trades".to_string(),
            }),
        );
        state.record_metric(
            "/api/trades/export",
            "GET",
            start_time.elapsed().as_millis() as f64,
            response.0.as_u16(),
        );
        return Err(response);
    }

    state.record_metric(
        "/api/trades/export",
        "GET",
        start_time.elapsed().as_millis() as f64,
        200,
    );

    Ok(trades
        .iter()
        .map(|t| serde_json::to_string(t).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(
            "
",
        ))
}

fn parse_pagination(
    limit: Option<usize>,
    offset: Option<usize>,
    cursor: Option<String>,
    max_window: Option<usize>,
) -> Result<(usize, usize, usize), (StatusCode, Json<ApiError>)> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "limit must be greater than 0".to_string(),
            }),
        ));
    }
    if limit > MAX_LIMIT {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: format!("limit must be <= {}", MAX_LIMIT),
            }),
        ));
    }

    let max_window = max_window.unwrap_or(MAX_WINDOW);
    if max_window == 0 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "max_window must be greater than 0".to_string(),
            }),
        ));
    }
    if max_window > MAX_WINDOW {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: format!("max_window must be <= {}", MAX_WINDOW),
            }),
        ));
    }

    let cursor = match (cursor, offset) {
        (Some(_), Some(_)) => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    error: "cursor and offset cannot be used together".to_string(),
                }),
            ));
        }
        (Some(value), None) => value.parse::<usize>().map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    error: "cursor must be a non-negative integer".to_string(),
                }),
            )
        })?,
        (None, Some(value)) => value,
        (None, None) => 0,
    };

    if limit > max_window {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "limit must be <= max_window".to_string(),
            }),
        ));
    }

    if cursor >= max_window {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "cursor must be less than max_window".to_string(),
            }),
        ));
    }

    let end = cursor.checked_add(limit).ok_or((
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: "cursor + limit overflow".to_string(),
        }),
    ))?;

    if end > max_window {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "cursor + limit must be <= max_window".to_string(),
            }),
        ));
    }

    Ok((limit, cursor, max_window))
}

fn parse_include_total(include_total: Option<bool>) -> bool {
    include_total.unwrap_or(true)
}

fn parse_date(date: &str) -> Result<NaiveDate, (StatusCode, Json<ApiError>)> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "date must be YYYY-MM-DD".to_string(),
            }),
        )
    })
}

fn validate_date_range(start: &str, end: &str) -> Result<(), (StatusCode, Json<ApiError>)> {
    let start_date = parse_date(start)?;
    let end_date = parse_date(end)?;
    if end_date < start_date {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "end date must be on or after start date".to_string(),
            }),
        ));
    }

    let range_days = end_date.signed_duration_since(start_date).num_days() + 1;
    if range_days > MAX_RANGE_DAYS {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: format!("date range too large (max {} days)", MAX_RANGE_DAYS),
            }),
        ));
    }

    Ok(())
}

fn storage_error_response(err: TradingError) -> (StatusCode, Json<ApiError>) {
    match err {
        TradingError::InvalidTradeData(message) => {
            (StatusCode::BAD_REQUEST, Json(ApiError { error: message }))
        }
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                error: format!("Failed to load trades: {}", other),
            }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, body::Body, http::Request, Router};
    use chrono::Utc;
    use std::io::Write;
    use std::sync::Arc;
    use tempfile::tempdir;
    use tokio::sync::Mutex;
    use tower::ServiceExt;

    use crate::metrics::MetricsCollector;
    use crate::storage::{DataStorage, StorageSettings};

    fn write_trades(dir: &std::path::Path, date: &str, trades: &[StoredTrade]) {
        let date_dir = dir.join(date);
        std::fs::create_dir_all(&date_dir).unwrap();
        let path = date_dir.join("trades_00.jsonl");
        let mut file = std::fs::File::create(path).unwrap();
        for trade in trades {
            let line = serde_json::to_string(trade).unwrap();
            writeln!(file, "{}", line).unwrap();
        }
    }

    async fn build_app(data_dir: &std::path::Path) -> Router {
        let storage = DataStorage::new(
            data_dir,
            StorageSettings {
                buffer_size: 16,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();
        let storage = Arc::new(Mutex::new(storage));
        let metrics = Arc::new(MetricsCollector::new());

        Router::new().nest("/api", create_api_router_with_metrics(metrics, storage))
    }

    #[tokio::test]
    async fn test_api_status_contract() {
        let dir = tempdir().unwrap();
        let date = Utc::now().format("%Y-%m-%d").to_string();
        let trades = vec![StoredTrade::new(10000, 100000000, false, 1700000000000)];
        write_trades(dir.path(), &date, &trades);

        let app = build_app(dir.path()).await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["status"], "running");
        assert_eq!(payload["total_trades_today"], 1);
        assert_eq!(payload["latest_trade_time"], "2023-11-14T22:13:20+00:00");
    }

    #[tokio::test]
    async fn test_trades_range_snapshot() {
        let dir = tempdir().unwrap();
        let date = "2024-01-15";
        let trades = vec![
            StoredTrade::new(10000, 100000000, false, 1700000000000),
            StoredTrade::new(10001, 100000000, true, 1700000001000),
            StoredTrade::new(10002, 100000000, false, 1700000002000),
        ];
        write_trades(dir.path(), date, &trades);

        let app = build_app(dir.path()).await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/trades/range?start=2024-01-15&end=2024-01-15&limit=2&offset=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let actual: serde_json::Value = serde_json::from_slice(&body).unwrap();

        let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/trades_range_snapshot.json");
        let expected_raw = std::fs::read_to_string(fixture_path).unwrap();
        let expected: serde_json::Value = serde_json::from_str(&expected_raw).unwrap();

        assert_eq!(actual, expected);
    }

    #[tokio::test]
    async fn test_trades_range_rejects_large_window() {
        let dir = tempdir().unwrap();
        let app = build_app(dir.path()).await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/trades/range?start=2024-01-01&end=2024-02-15")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}
