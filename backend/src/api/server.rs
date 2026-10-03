#![warn(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::cargo,
    rust_2018_idioms,
    missing_docs,
    missing_debug_implementations,
    trivial_numeric_casts,
    unused_extern_crates,
    unused_import_braces,
    unused_qualifications,
    unused_results
)]
#![allow(
    clippy::module_name_repetitions,
    clippy::must_use_candidate,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    // Cargo's dependency graph legitimately contains parallel major versions from the web,
    // TLS, benchmarking, and cross-platform stacks. This lint cannot distinguish those from
    // actionable direct-dependency duplication.
    clippy::multiple_crate_versions
)]

//! HTTP/TLS serving and the metrics endpoint.
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::Router;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use std::time::Duration;
use tokio::sync::watch;

use crate::{api::auth, config::TlsPaths};
use metrics_exporter_prometheus::PrometheusHandle;

async fn wait_for_shutdown(mut shutdown_rx: watch::Receiver<bool>) {
    loop {
        if shutdown_triggered(&shutdown_rx) {
            break;
        }
        if shutdown_rx.changed().await.is_err() {
            break;
        }
    }
}
#[derive(Clone)]
struct MetricsState {
    handle: PrometheusHandle,
    metrics_token: Option<String>,
}

async fn metrics_handler(State(state): State<MetricsState>) -> String {
    state.handle.render()
}

async fn require_metrics_token(
    State(state): State<MetricsState>,
    request: Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, StatusCode> {
    let Some(token) = state.metrics_token.as_ref() else {
        return Ok(next.run(request).await);
    };

    if auth::token_matches(request.headers(), token, "x-metrics-token") {
        Ok(next.run(request).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

pub async fn run_metrics_server(
    handle: PrometheusHandle,
    host: String,
    port: u16,
    metrics_token: Option<String>,
    shutdown_rx: watch::Receiver<bool>,
    tls: Option<TlsPaths>,
) {
    let state = MetricsState {
        handle,
        metrics_token,
    };
    let app = Router::new()
        .route("/metrics", axum::routing::get(metrics_handler))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_metrics_token,
        ))
        .with_state(state);

    serve_with_optional_tls(
        app,
        host,
        port,
        tls,
        shutdown_rx,
        "Metrics server",
        "/metrics",
    )
    .await;
}

pub async fn serve_with_optional_tls(
    app: Router,
    host: String,
    port: u16,
    tls: Option<TlsPaths>,
    shutdown_rx: watch::Receiver<bool>,
    label: &str,
    path: &str,
) {
    let addr: std::net::SocketAddr = format!("{host}:{port}")
        .parse()
        .expect("Invalid bind address");

    let handle = Handle::new();
    let shutdown_handle = handle.clone();
    let shutdown_task = tokio::spawn(async move {
        wait_for_shutdown(shutdown_rx).await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(30)));
    });

    if let Some(tls_paths) = tls {
        let config = RustlsConfig::from_pem_file(tls_paths.cert_path, tls_paths.key_path)
            .await
            .expect("Failed to load TLS certificate/key");
        tracing::info!("{label} listening on https://{addr}{path}");
        axum_server::bind_rustls(addr, config)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .expect("Failed to start TLS server");
    } else {
        tracing::info!("{label} listening on http://{addr}{path}");
        axum_server::bind(addr)
            .handle(handle)
            .serve(app.into_make_service())
            .await
            .expect("Failed to start HTTP server");
    }
    shutdown_task.abort();
    let _ = shutdown_task.await;
}

fn shutdown_triggered(rx: &watch::Receiver<bool>) -> bool {
    *rx.borrow()
}
