//! Initialize configured service subscriptions at startup; other display markets stay lazy.
use super::{
    lifecycle::TaskSupervisor, market::MarketContext, persistence::Persistence, state::AppContext,
};
use crate::{
    api::websocket::AppState,
    config::Config,
    error::{Result, TradingError},
    history::scheduler::HistoryScheduler,
};
use metrics_exporter_prometheus::PrometheusHandle;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::OnceCell;

#[derive(Clone)]
pub(crate) struct MarketRegistry(Arc<Inner>);
struct Inner {
    config: Config,
    markets: BTreeMap<String, OnceCell<ReadyMarket>>,
    tasks: TaskSupervisor,
    metrics: Option<PrometheusHandle>,
    selection: HistoryScheduler,
    initialized: tokio::sync::watch::Sender<()>,
}
pub(super) struct ReadyMarket {
    pub app: AppContext,
    pub market: Arc<MarketContext>,
    pub persistence: Arc<Persistence>,
}

impl MarketRegistry {
    pub(crate) fn new(
        config: Config,
        tasks: TaskSupervisor,
        metrics: Option<PrometheusHandle>,
        selection: HistoryScheduler,
    ) -> Self {
        let markets = config
            .markets
            .iter()
            .map(|instrument| (instrument.symbol().to_owned(), OnceCell::new()))
            .collect();
        Self(Arc::new(Inner {
            config,
            markets,
            tasks,
            metrics,
            selection,
            initialized: tokio::sync::watch::channel(()).0,
        }))
    }

    pub(crate) fn contains(&self, symbol: &str) -> bool {
        self.0.markets.contains_key(symbol)
    }
    pub(crate) fn symbols(&self) -> Vec<String> {
        self.0.markets.keys().cloned().collect()
    }
    pub(crate) fn market(&self, symbol: &str) -> Option<Arc<MarketContext>> {
        self.ready(symbol).map(|ready| ready.market.clone())
    }
    pub(crate) async fn wait_market(&self, symbol: &str) -> Arc<MarketContext> {
        let mut initialized = self.0.initialized.subscribe();
        loop {
            if let Some(market) = self.market(symbol) {
                return market;
            }
            initialized
                .changed()
                .await
                .expect("market registry is alive");
        }
    }

    fn ready(&self, symbol: &str) -> Option<&ReadyMarket> {
        self.0.markets.get(symbol)?.get()
    }
    pub(super) fn initialized(&self) -> impl Iterator<Item = &ReadyMarket> {
        self.0.markets.values().filter_map(OnceCell::get)
    }

    pub(crate) async fn open_chart(&self, symbol: &str) -> Result<AppState> {
        let entry = self
            .0
            .markets
            .get(symbol)
            .ok_or_else(|| TradingError::ConfigError("unsupported market symbol".into()))?;
        let ready = entry
            .get_or_try_init(|| async {
                if *self.0.tasks.subscribe().borrow() {
                    return Err(TradingError::SystemError("backend is shutting down".into()));
                }
                let instrument =
                    crate::domain::Instrument::from_symbol(symbol).expect("configured instrument");
                let app = AppContext::for_instrument(&self.0.config, instrument)?;
                let (market, persistence) = super::runtime::start_market(
                    &app,
                    &self.0.tasks,
                    self.0.metrics.clone(),
                    self.0.selection.clone(),
                )
                .await?;
                if app.config.collection.mode == crate::config::CollectionMode::Service && !app.config.collection.instruments.contains(&instrument) {
                    market.health.update_component("collection", crate::health::HealthStatus::Degraded, Some("live collection is disabled for this instrument; configure collection.instruments or --collect".into()));
                }
                Ok(ReadyMarket {
                    app,
                    market,
                    persistence,
                })
            })
            .await?;
        self.0.initialized.send_replace(());
        Ok(AppState {
            symbol: symbol.to_owned(),
            features: ready.app.research.features.clone(),
            orderbook: ready.app.orderbook.clone(),
            tx: ready.app.live_tx.clone(),
            open_interest_profile: ready.app.open_interest_profile.clone(),
            shutdown_rx: self.0.tasks.subscribe(),
        })
    }

    /// HTTP inspection never activates an unseen chart or opens its files.
    pub(crate) fn http_routes(&self) -> axum::Router {
        use axum::{routing::any, Router};
        let default = &self.0.config.binance.symbol;
        let health = (self.clone(), default.clone(), RouteKind::Health);
        let mut router = Router::new()
            .nest("/api", self.proxy(default, RouteKind::Data))
            .nest("/admin", self.proxy(default, RouteKind::Admin))
            .merge(
                Router::new()
                    .route("/health", any(dispatch))
                    .route("/health/{*path}", any(dispatch))
                    .with_state(health),
            );
        for symbol in self.0.markets.keys() {
            router = router
                .nest(
                    &format!("/api/markets/{symbol}"),
                    self.proxy(symbol, RouteKind::Data),
                )
                .nest(
                    &format!("/markets/{symbol}"),
                    self.proxy(symbol, RouteKind::Health),
                );
        }
        router
    }

    fn proxy(&self, symbol: &str, kind: RouteKind) -> axum::Router {
        axum::Router::new()
            .fallback(dispatch)
            .with_state((self.clone(), symbol.to_owned(), kind))
    }
}

#[derive(Clone, Copy)]
enum RouteKind {
    Data,
    Health,
    Admin,
}

async fn dispatch(
    axum::extract::State((registry, symbol, kind)): axum::extract::State<(
        MarketRegistry,
        String,
        RouteKind,
    )>,
    request: axum::extract::Request,
) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse, Json};
    use tower::ServiceExt;
    // Preserve authentication even when the market has not been initialized.
    if matches!(kind, RouteKind::Admin)
        && registry
            .0
            .config
            .security
            .admin_token
            .as_ref()
            .is_some_and(|token| {
                !crate::api::auth::token_matches(request.headers(), token, "x-admin-token")
            })
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(ready) = registry.ready(&symbol) else {
        let status = if matches!(kind, RouteKind::Health) {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        return (status, Json(serde_json::json!({"status":"idle", "symbol":symbol, "message":"market initializes when its chart is opened"}))).into_response();
    };
    let app = &ready.app;
    if matches!(kind, RouteKind::Data) && request.uri().path() == "/collection" {
        return Json(serde_json::json!({"mode":app.config.collection.mode, "subscriptions":app.config.collection.instruments,
            "symbol":symbol, "events_committed":app.research.events.committed_sequence(),
            "revisions_committed":app.research.minutes.committed_sequence(), "feature_schema_version":crate::research::FEATURE_SCHEMA,
            "feature_artifact_sha256":crate::research::feature_hash()})).into_response();
    }
    let router = match kind {
        RouteKind::Data => crate::api::http::create_api_router_with_metrics(
            app.metrics.clone(),
            app.storage.clone(),
        )
        .merge(app.orderbook.clone().router())
        .merge(crate::api::research::router(
            app.research.clone(),
            symbol.clone(),
            app.orderbook.clone(),
        )),
        RouteKind::Health => crate::health::health_routes(app.health_manager.clone()),
        RouteKind::Admin => crate::api::admin::admin_routes(
            app.storage.clone(),
            app.config.security.admin_token.clone(),
        ),
    };
    router
        .oneshot(request)
        .await
        .expect("router service is infallible")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    fn registry(path: &std::path::Path) -> (MarketRegistry, TaskSupervisor) {
        let mut config = Config::default();
        config.storage.data_dir = path.to_owned();
        config.markets = crate::domain::Instrument::ALL.to_vec();
        config.data_management.enable_indicator_backfill = false;
        config.binance.api_base_url = "http://127.0.0.1:1".into();
        config.binance.spot_api_base_url = "http://127.0.0.1:1".into();
        config.security.admin_token = Some("test-token".into());
        let tasks = TaskSupervisor::new();
        (
            MarketRegistry::new(config, tasks.clone(), None, HistoryScheduler::new()),
            tasks,
        )
    }

    async fn status(registry: &MarketRegistry, uri: &str, authorized: bool) -> StatusCode {
        let mut request = Request::builder().uri(uri);
        if authorized {
            request = request.header("x-admin-token", "test-token");
        }
        registry
            .http_routes()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn startup_and_http_inspection_never_initialize_unseen_markets() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("data");
        let (registry, tasks) = registry(&data);
        assert_eq!(registry.initialized().count(), 0);
        assert!(!data.exists());
        assert_eq!(status(&registry, "/health", false).await, StatusCode::OK);
        assert_eq!(
            status(&registry, "/markets/ENAUSDT/health/detailed", false).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&registry, "/api/markets/ENAUSDT/status", false).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            status(&registry, "/admin/storage", false).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(&registry, "/admin/storage", true).await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(!data.exists());
        assert!(registry.open_chart("UNKNOWN").await.is_err());
        assert!(!data.exists());

        let btc = registry.open_chart("BTCUSDT").await.unwrap();
        assert_eq!(btc.symbol, "BTCUSDT");
        assert!(data.join("futures_trades").exists());
        assert!(!data.join("markets/ENAUSDT").exists());
        assert!(registry.market("ENAUSDT").is_none());
        assert_eq!(
            status(&registry, "/api/status", false).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&registry, "/api/markets/BTCUSDT/status", false).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&registry, "/health/detailed", false).await,
            StatusCode::OK
        );
        assert_eq!(
            status(&registry, "/admin/storage", true).await,
            StatusCode::OK
        );
        assert_eq!(registry.initialized().count(), 1);
        tasks.trigger();
        tasks.join().await.unwrap();
        for ready in registry.initialized() {
            ready.persistence.save(&ready.market.state).await.unwrap();
        }
        assert!(!data.join("markets/ENAUSDT").exists()); // Shutdown cannot create it either.
    }

    #[derive(Clone)]
    struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn ena_checkpoint_is_silent_until_first_open_and_is_restored_only_once() {
        use crate::{
            indicators::candles::{EnhancedCandlestickBuilder, IndicatorConfig, TradeType},
            storage::checkpoints,
        };
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("data");
        let ena = data.join("markets/ENAUSDT");
        let (registry, tasks) = registry(&data);
        let now = crate::domain::time::current_unix_time();
        let mut builder = EnhancedCandlestickBuilder::with_config(
            60,
            &IndicatorConfig {
                weekly_session_start_utc: chrono::NaiveTime::parse_from_str(
                    &registry.0.config.trading.vwap_session_start_utc,
                    "%H:%M",
                )
                .unwrap(),
            },
        );
        let _ = builder.process_supplemental_trade(0.2, 10.0, true, now, TradeType::Spot);
        checkpoints::save(
            &checkpoints::checkpoint_path(&ena),
            &builder.indicator_checkpoint(now),
        )
        .unwrap();
        let logs = LogBuffer(Arc::new(std::sync::Mutex::new(Vec::new())));
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        registry.open_chart("BTCUSDT").await.unwrap();
        assert!(!String::from_utf8(logs.0.lock().unwrap().clone())
            .unwrap()
            .contains("ENAUSDT"));
        assert!(!ena.join("futures_trades").exists());
        assert_eq!(
            crate::storage::DataStorage::dir_size_bytes(&data),
            0,
            "BTC storage scans must not traverse the ENA checkpoint"
        );
        let (first, second) = tokio::join!(
            registry.open_chart("ENAUSDT"),
            registry.open_chart("ENAUSDT")
        );
        let first = first.unwrap();
        let second = second.unwrap();
        assert!(first.tx.same_channel(&second.tx));
        let again = registry.open_chart("ENAUSDT").await.unwrap();
        assert!(first.tx.same_channel(&again.tx));
        assert_eq!(registry.initialized().count(), 2);
        let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(output.contains("ENAUSDT"));
        assert_eq!(
            output
                .matches("restored cumulative indicator state")
                .count(),
            1
        );
        assert!(ena.join("futures_trades").exists());
        tasks.trigger();
        tasks.join().await.unwrap();
    }

    #[tokio::test]
    async fn inaccessible_unseen_market_does_not_break_btc_and_can_retry_when_opened() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("data");
        std::fs::create_dir_all(data.join("markets")).unwrap();
        let ena = data.join("markets/ENAUSDT");
        std::fs::write(&ena, "not a directory").unwrap();
        let (registry, tasks) = registry(&data);
        registry.open_chart("BTCUSDT").await.unwrap();
        assert!(registry.market("ENAUSDT").is_none());
        assert!(registry.open_chart("ENAUSDT").await.is_err());
        assert!(registry.market("ENAUSDT").is_none());
        std::fs::remove_file(&ena).unwrap();
        registry.open_chart("ENAUSDT").await.unwrap();
        assert!(registry.market("ENAUSDT").is_some());
        tasks.trigger();
        tasks.join().await.unwrap();
    }
}
