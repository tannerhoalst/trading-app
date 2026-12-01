//! Read-only durable decision inputs. The captured sequence is the replay boundary.
use crate::research::Research;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use serde::Deserialize;

#[derive(Clone)]
struct ResearchState {
    orderbook: crate::orderbook::Hub,
    research: Research,
    symbol: String,
}
#[derive(Deserialize)]
struct AsOf {
    at_ms: u64,
    from_ms: u64,
    to_ms: u64,
    through_sequence: Option<u64>,
}
#[derive(Deserialize)]
struct Revisions {
    after: u64,
    limit: Option<usize>,
}
type Error = (StatusCode, String);
fn internal(error: impl ToString) -> Error {
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

pub fn router(research: Research, symbol: String, orderbook: crate::orderbook::Hub) -> Router {
    Router::new()
        .route("/research/as-of", get(snapshot))
        .route("/research/revisions", get(revisions))
        .route("/research/features", get(features))
        .with_state(ResearchState {
            research,
            symbol,
            orderbook,
        })
}
async fn snapshot(
    State(state): State<ResearchState>,
    Query(query): Query<AsOf>,
) -> Result<Json<crate::research::Snapshot>, Error> {
    if query.to_ms <= query.from_ms || query.to_ms - query.from_ms > 31 * 86_400_000 {
        return Err((
            StatusCode::BAD_REQUEST,
            "require an event-time range of at most 31 days".into(),
        ));
    }
    let through = state.research.minutes.committed_sequence();
    if query.through_sequence.is_some_and(|n| n > through) {
        return Err((StatusCode::BAD_REQUEST, "sequence is not committed".into()));
    }
    let permit = state
        .research
        .query_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            (
                StatusCode::TOO_MANY_REQUESTS,
                "research queries busy".into(),
            )
        })?;
    let directory = state.research.minutes.directory().to_owned();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::research::as_of_range(
            &directory,
            &state.symbol,
            query.at_ms,
            query.through_sequence.unwrap_or(through),
            query.from_ms.div_ceil(1000),
            query.to_ms.div_ceil(1000),
        )
    })
    .await
    .map_err(internal)?
    .map(Json)
    .map_err(internal)
}
async fn revisions(
    State(state): State<ResearchState>,
    Query(query): Query<Revisions>,
) -> Result<Json<serde_json::Value>, Error> {
    let limit = query.limit.unwrap_or(16);
    if !(1..=64).contains(&limit) {
        return Err((StatusCode::BAD_REQUEST, "limit must be 1..64".into()));
    }
    let through = state.research.minutes.committed_sequence();
    if query.after > through {
        return Err((
            StatusCode::CONFLICT,
            "cursor exceeds this journal; verify dataset identity".into(),
        ));
    }
    let permit = state
        .research
        .query_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            (
                StatusCode::TOO_MANY_REQUESTS,
                "research queries busy".into(),
            )
        })?;
    let directory = state.research.minutes.directory().to_owned();
    let records = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        crate::research::records(&directory, &state.symbol, query.after, through, limit)
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    let next = records.last().map_or(query.after, |r| r.sequence);
    Ok(Json(
        serde_json::json!({"schema_version":2, "feature_schema_version":2, "committed_through":through, "next_cursor":next, "records":records}),
    ))
}

#[derive(Deserialize)]
struct FeatureQuery {
    #[serde(default)]
    include_orderbook: bool,
    timeframe: Option<String>,
    require_eligible: Option<bool>,
    scheduled_at_ms: Option<u64>,
}
async fn features(
    State(state): State<ResearchState>,
    Query(query): Query<FeatureQuery>,
) -> Result<Json<serde_json::Value>, Error> {
    let timeframe = query.timeframe.as_deref().unwrap_or("5m");
    if !crate::features::TIMEFRAMES.contains(&timeframe) {
        return Err((
            StatusCode::BAD_REQUEST,
            "unsupported feature timeframe".into(),
        ));
    }
    if query.include_orderbook && query.scheduled_at_ms.is_none() {
        return Err((
            StatusCode::BAD_REQUEST,
            "decision book requires a scheduled cutoff".into(),
        ));
    }
    if let Some(cutoff) = query.scheduled_at_ms {
        if timeframe != "5m" || !crate::features::is_decision_slot(cutoff) {
            return Err((StatusCode::BAD_REQUEST, "unsupported decision slot".into()));
        }
        let mut envelope = state.research.features.scheduled(cutoff).ok_or((
            StatusCode::SERVICE_UNAVAILABLE,
            "scheduled publication unavailable".into(),
        ))?;
        if query.include_orderbook {
            let book = state.orderbook.scheduled(cutoff);
            // Let the first strictly later durable batch close the book prefix.
            if book.is_none() && crate::orderbook::now_ms() < cutoff + 750 {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    "scheduled book pending".into(),
                ));
            }
            envelope["decision_book"] = book.flatten().unwrap_or(serde_json::Value::Null);
        }
        if query.require_eligible.unwrap_or(true)
            && ((query.include_orderbook
                && !envelope["decision_book"]["normalized_ofi_30s"].is_number())
                || envelope["eligibility"]["eligible_for_decision"] != true
                || envelope["served_at_ms"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_sub(cutoff)
                    > 3000)
        {
            return Err((StatusCode::SERVICE_UNAVAILABLE, envelope.to_string()));
        }
        return Ok(Json(envelope));
    }
    // Default 5m is published continuously without a browser. Other views are requested
    // explicitly; keep the subscription alive while waiting for a fresh publication.
    let mut subscription = state.research.features.subscribe(timeframe).unwrap();
    let wait = async {
        loop {
            if let Some(publication) = state.research.features.latest(timeframe) {
                let envelope = publication.decision_envelope();
                if query.require_eligible.unwrap_or(true)
                    && envelope["eligibility"]["eligible_for_decision"] != true
                {
                    return Err((StatusCode::SERVICE_UNAVAILABLE, envelope.to_string()));
                }
                return Ok(Json(envelope));
            }
            subscription.changed().await.map_err(internal)?;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), wait)
        .await
        .unwrap_or_else(|_| {
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "feature publisher has no fresh output".into(),
            ))
        })
}
