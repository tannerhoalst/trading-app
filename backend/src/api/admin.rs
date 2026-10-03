use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::Json,
    routing::get,
    Router,
};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::api::auth::token_matches;
use crate::storage::DataStorage;

#[derive(Clone)]
pub struct AdminState {
    storage: Arc<Mutex<DataStorage>>,
    admin_token: Option<String>,
}

#[derive(Serialize)]
struct StorageQueueStats {
    depth: usize,
    total_dropped: u64,
    total_write_errors: u64,
    last_error: Option<String>,
}

#[derive(Serialize)]
struct AdminStatus {
    status: String,
    storage_queue: StorageQueueStats,
}

pub fn admin_routes(storage: Arc<Mutex<DataStorage>>, admin_token: Option<String>) -> Router {
    Router::new()
        .route("/", get(admin_status))
        .route("/storage", get(storage_status))
        .route_layer(middleware::from_fn_with_state(
            AdminState {
                storage: storage.clone(),
                admin_token: admin_token.clone(),
            },
            require_admin_token,
        ))
        .with_state(AdminState {
            storage,
            admin_token,
        })
}

async fn admin_status(State(state): State<AdminState>) -> Json<AdminStatus> {
    let storage = state.storage.lock().await;
    let stats = storage.stats();
    let storage_queue = StorageQueueStats {
        depth: stats
            .current_buffer_size
            .load(std::sync::atomic::Ordering::Relaxed),
        total_dropped: stats
            .total_dropped_trades
            .load(std::sync::atomic::Ordering::Relaxed),
        total_write_errors: stats
            .total_write_errors
            .load(std::sync::atomic::Ordering::Relaxed),
        last_error: storage.last_error(),
    };

    Json(AdminStatus {
        status: "ok".to_string(),
        storage_queue,
    })
}

async fn storage_status(State(state): State<AdminState>) -> Json<StorageQueueStats> {
    let storage = state.storage.lock().await;
    let stats = storage.stats();
    Json(StorageQueueStats {
        depth: stats
            .current_buffer_size
            .load(std::sync::atomic::Ordering::Relaxed),
        total_dropped: stats
            .total_dropped_trades
            .load(std::sync::atomic::Ordering::Relaxed),
        total_write_errors: stats
            .total_write_errors
            .load(std::sync::atomic::Ordering::Relaxed),
        last_error: storage.last_error(),
    })
}

async fn require_admin_token(
    State(state): State<AdminState>,
    request: Request,
    next: Next,
) -> Result<axum::response::Response, StatusCode> {
    let Some(token) = state.admin_token.as_ref() else {
        return Ok(next.run(request).await);
    };

    if token_matches(request.headers(), token, "x-admin-token") {
        Ok(next.run(request).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

#[cfg(test)]
mod tests {
    use super::admin_routes;
    use crate::storage::{DataStorage, StorageSettings};
    use axum::{body::Body, http::Request, Router};
    use std::sync::Arc;
    use tempfile::tempdir;
    use tokio::sync::Mutex;
    use tower::ServiceExt;

    #[tokio::test]
    async fn test_admin_requires_token_when_configured() {
        let dir = tempdir().unwrap();
        let storage = DataStorage::new(
            dir.path(),
            StorageSettings {
                buffer_size: 4,
                flush_interval_secs: 1,
                fsync_on_flush: false,
            },
        )
        .unwrap();
        let storage = Arc::new(Mutex::new(storage));

        let app: Router = admin_routes(storage, Some("secret".to_string()));

        let response = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("Authorization", "Bearer secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }
}
