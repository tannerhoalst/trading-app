//! Binance BTC perpetual L2 capture and one deterministic feature implementation for live/replay.
pub mod archive;
pub mod engine;
pub mod journal;
mod live;
#[cfg(test)]
mod tests;
use engine::Engine;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub websocket_url: String,
    pub snapshot_url: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            websocket_url: "wss://fstream.binance.com/public/stream?streams=btcusdt@depth@0ms"
                .into(),
            snapshot_url: "https://fapi.binance.com/fapi/v1/depth?symbol=BTCUSDT&limit=1000".into(),
        }
    }
}
pub fn artifact() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    // Receipts pin the transition implementation. The read-only execution projection
    // is independently pinned in replay bundles and does not change captured state.
    HASH.get_or_init(|| {
        journal::hash(
            include_str!("engine.rs")
                .strip_suffix("\npub mod execution;\n")
                .expect("execution module declaration")
                .as_bytes(),
        )
    })
    .as_str()
}
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn now_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}
struct State {
    scheduled: engine::execution::ScheduledBook,
    engine: Engine,
    revision: u64,
    epoch: String,
    receipt: Option<journal::Receipt>,
    published_at_ms: u64,
    error: Option<String>,
    transport_error: Option<String>,
    dataset: Option<String>,
    sources: std::collections::BTreeMap<u64, String>,
}
#[derive(Clone)]
pub struct Hub {
    state: Arc<Mutex<State>>,
    pub dir: PathBuf,
    pub config: Config,
    pub symbol: String,
    pub health: Option<Arc<crate::health::HealthManager>>,
}
impl Hub {
    pub fn new(root: &Path, symbol: &str, config: Config) -> Self {
        let initial = if symbol != "BTCUSDT" {
            "order-book features support BTCUSDT perpetuals only"
        } else if !config.enabled {
            "book collection disabled"
        } else {
            "awaiting book collection"
        };
        Self {
            state: Arc::new(Mutex::new(State {
                scheduled: Default::default(),
                engine: Engine::default(),
                revision: 0,
                epoch: format!("{}-{}", std::process::id(), now_ns()),
                receipt: None,
                published_at_ms: 0,
                error: Some(initial.into()),
                transport_error: Some(initial.into()),
                dataset: None,
                sources: std::collections::BTreeMap::new(),
            })),
            dir: root.join("orderbook"),
            config,
            symbol: symbol.into(),
            health: None,
        }
    }
    pub(crate) fn scheduled(&self, cutoff: u64) -> Option<Option<serde_json::Value>> {
        let state = self.state.lock().unwrap();
        (state.scheduled.cutoff == Some(cutoff)).then(|| state.scheduled.observation.clone())
    }
    fn error(&self, error: String) {
        if let Some(health) = &self.health {
            health.update_component(
                "orderbook",
                crate::health::HealthStatus::Degraded,
                Some(error.clone()),
            );
        }
        self.state.lock().unwrap().transport_error = Some(error);
    }
    pub async fn run(self, shutdown: tokio::sync::watch::Receiver<bool>) {
        live::run(self, shutdown).await;
    }
    pub fn router(self) -> axum::Router {
        axum::Router::new()
            .route("/orderbook", axum::routing::get(query))
            .route("/orderbook/quote", axum::routing::get(quote))
            .with_state(self)
    }
}
async fn quote(
    axum::extract::State(hub): axum::extract::State<Hub>,
) -> Result<axum::Json<serde_json::Value>, axum::http::StatusCode> {
    let s = hub.state.lock().unwrap();
    let unavailable = axum::http::StatusCode::SERVICE_UNAVAILABLE;
    if !hub.config.enabled
        || hub.symbol != "BTCUSDT"
        || s.error.is_some()
        || s.transport_error.is_some()
    {
        return Err(unavailable);
    }
    let receipt = s.receipt.as_ref().ok_or(unavailable)?;
    let mut event = engine::execution::quote(
        &s.engine,
        receipt,
        s.published_at_ms.max(receipt.durable_available_at_ms),
        now_ms(),
    )
    .ok_or(unavailable)?;
    event["capture_id"] = serde_json::json!(receipt.capture_id);
    event["gap_count"] = serde_json::json!(s.engine.gaps);
    Ok(axum::Json(event))
}
#[derive(Deserialize)]
pub(crate) struct Query {
    #[serde(default = "default_timeframe")]
    pub timeframe: String,
    pub from: Option<u64>,
    pub epoch: Option<String>,
    pub revision: Option<u64>,
    #[serde(default)]
    pub decision: bool,
}
fn default_timeframe() -> String {
    "1m".into()
}
async fn query(
    axum::extract::State(hub): axum::extract::State<Hub>,
    axum::extract::Query(q): axum::extract::Query<Query>,
) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse, Json};
    let interval = match q.timeframe.as_str() {
        "1m" => 60_000,
        "5m" => 300_000,
        "15m" => 900_000,
        "30m" => 1_800_000,
        "1h" => 3_600_000,
        "4h" => 14_400_000,
        "1d" => 86_400_000,
        _ => return (StatusCode::BAD_REQUEST, "unsupported timeframe").into_response(),
    };
    let (eligible, body) = publication(&hub, &q, interval);
    let status = if q.decision && !eligible {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::OK
    };
    (status, Json(body)).into_response()
}
pub(crate) fn publication(hub: &Hub, q: &Query, interval: u64) -> (bool, serde_json::Value) {
    let now = now_ms();
    let s = hub.state.lock().unwrap();
    let features = s.engine.features(now);
    let eligible = hub.config.enabled
        && hub.symbol == "BTCUSDT"
        && s.error.is_none()
        && s.transport_error.is_none()
        && features.synchronized
        && features.windows.iter().all(|w| w.normalized_ofi.is_some())
        && now.saturating_sub(s.published_at_ms) <= engine::STALE_MS;
    let mut reasons = Vec::new();
    if let Some(error) = &s.transport_error {
        reasons.push(error.clone());
    }
    if !features.synchronized {
        reasons.push(features.reason.clone());
    }
    if features.windows.iter().any(|w| w.ofi.is_none()) {
        reasons.push("OFI window warmup or coverage gap".into());
    }
    if now.saturating_sub(s.published_at_ms) > engine::STALE_MS {
        reasons.push("stale durable publication".into());
    }
    let patch = q.epoch.as_ref() == Some(&s.epoch) && q.revision.is_some_and(|r| r <= s.revision);
    // All mutable rollups are in the current/previous timeframe. A skipped cursor gets a full snapshot.
    let contiguous = patch && q.from.is_some();
    let from = q
        .from
        .unwrap_or(now.saturating_sub(interval * 2000))
        .max(now.saturating_sub(engine::RETENTION_MS));
    let from = from / interval * interval;
    let rows = if q.decision {
        Vec::new()
    } else {
        engine::bars(&s.engine.minutes, interval, now, from)
    };
    let row_sources: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let sources: std::collections::BTreeSet<_> = s
                .engine
                .minutes
                .range(row.time..row.time + interval)
                .map(|(&time, _)| s.sources.get(&time).map(String::as_str).unwrap_or("live"))
                .collect();
            serde_json::json!({"time":row.time,"sources":sources})
        })
        .collect();
    (
        eligible,
        serde_json::json!({"schema":engine::SCHEMA,"artifact_sha256":artifact(),"symbol":hub.symbol,"venue":"binance","market":"perpetual","bands":["best",1,5,10],
        "timeframe":q.timeframe,"epoch":s.epoch,"revision":s.revision,"replace":!contiguous,"retained_from_ms":now.saturating_sub(engine::RETENTION_MS),
        "eligible":eligible,"eligibility_reasons":reasons,"status":s.transport_error.as_deref().or(s.error.as_deref()).unwrap_or(&features.reason),"features":features,"bars":rows,"bar_sources":row_sources,
        "receipt":s.receipt,"published_at_ms":s.published_at_ms,"served_at_ms":now,"feature_as_of_ms":now,"dataset":s.dataset,
        "capture_clock":"local_receive_time","capture_stream":hub.config.websocket_url,"historical_clock":"provider_receive_time","normalization":"sum_ofi / time_weighted_mean_best_depth"}),
    )
}
