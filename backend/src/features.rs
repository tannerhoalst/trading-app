//! Supervised feature publisher. Committed input is coalesced without slowing collection.
use crate::{
    domain::{time::current_unix_time, TotalData},
    storage::{journal::CommitHead, minute_buffer::PRICE_HISTORY_MINUTES},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::watch,
};

pub const TIMEFRAMES: [&str; 7] = ["1m", "5m", "15m", "30m", "1h", "4h", "1d"];
const MAX_MESSAGE: u64 = 64 * 1024 * 1024;
const MAX_STALE_MS: u64 = 10_000;

#[derive(Deserialize)]
struct Schedule {
    interval_ms: u64,
    offset_ms: u64,
}
pub(crate) fn last_slot(at: u64) -> Option<u64> {
    static SCHEDULE: OnceLock<Schedule> = OnceLock::new();
    let schedule = SCHEDULE.get_or_init(|| {
        serde_json::from_str(include_str!("../../packages/market-features/schedule.json")).unwrap()
    });
    Some(
        at.checked_sub(schedule.offset_ms)? / schedule.interval_ms * schedule.interval_ms
            + schedule.offset_ms,
    )
}
pub fn is_decision_slot(at: u64) -> bool {
    last_slot(at) == Some(at)
}
struct ScheduledInput {
    cutoff: u64,
    head: CommitHead,
    rows: Vec<TotalData>,
}
#[derive(Default)]
struct Input {
    rows: BTreeMap<u64, TotalData>,
    dirty: BTreeSet<u64>,
    head: CommitHead,
    scheduled: Option<ScheduledInput>,
}
struct View {
    sender: watch::Sender<Option<Arc<Publication>>>,
    revision: u64,
}
struct Inner {
    symbol: String,
    epoch: String,
    input: Mutex<Input>,
    scheduled: Mutex<Option<Value>>,
    views: Mutex<BTreeMap<&'static str, View>>,
}
#[derive(Clone)]
pub struct FeatureHub(Arc<Inner>);
#[derive(Debug)]
pub struct Publication {
    pub revision: u64,
    pub base_revision: Option<u64>,
    pub published_at_ms: u64,
    header: Value,
    snapshot: OnceLock<Arc<str>>,
    bars: Arc<BTreeMap<u64, Arc<ChartBar>>>,
    delta: OnceLock<Arc<str>>,
    compact_delta: OnceLock<Arc<str>>,
    changes: Vec<Arc<ChartBar>>,
    overlays_changed: bool,
    pub decision: Value,
    frame: Frame,
}
impl Publication {
    pub fn message_since(&self, delivered: Option<u64>, compact_overlays: bool) -> &str {
        let delta = delivered.is_some() && delivered == self.base_revision;
        let reuse_overlays = delta && compact_overlays && !self.overlays_changed;
        let cache = if reuse_overlays {
            &self.compact_delta
        } else if delta {
            &self.delta
        } else {
            &self.snapshot
        };
        cache.get_or_init(|| {
            let mut header = self.header.clone();
            if reuse_overlays {
                header["overlays_unchanged"] = json!(true);
            } else {
                header["us_session_ranges"] = self.frame.us_session_ranges.as_deref().unwrap().clone();
            }
            if delta {
                header["type"] = json!("feature_delta");
                header["base_revision"] = json!(self.base_revision);
                header["removed"] = json!(&self.frame.removed);
                encode_publication(&header, &self.changes).expect("validated chart JSON")
            } else {
                let ordered: Vec<_> = self.bars.values().collect();
                let text = encode_publication(&header, &ordered).expect("validated chart JSON");
                metrics::gauge!("feature_snapshot_bytes", "symbol" => self.frame.symbol.clone(), "timeframe" => self.frame.timeframe.clone()).set(text.len() as f64);
                text
            }
        })
    }
    pub fn is_fresh(&self) -> bool {
        current_unix_time().saturating_sub(self.published_at_ms) <= MAX_STALE_MS
    }
    pub fn decision_envelope(&self) -> Value {
        let now = current_unix_time();
        let elapsed = now.saturating_sub(self.frame.input_cutoff_ms);
        let mut eligibility = self.decision["eligibility"].clone();
        let expired = eligibility["source_age_ms"]
            .as_u64()
            .is_none_or(|age| age.saturating_add(elapsed) > 120_000)
            || eligibility["feeds"].as_array().is_none_or(|feeds| {
                feeds.iter().any(|feed| {
                    feed["age_ms"]
                        .as_u64()
                        .is_none_or(|age| age.saturating_add(elapsed) > 120_000)
                })
            });
        if expired {
            eligibility["eligible_for_decision"] = json!(false);
            if let Some(reasons) = eligibility["reasons"].as_array_mut() {
                reasons.push(json!("inputs_expired_before_delivery"));
            }
        }
        eligibility["checked_at_ms"] = json!(now);
        json!({"schema_version": 2, "feature_schema_version": crate::research::FEATURE_SCHEMA,
            "symbol": self.frame.symbol, "timeframe": self.frame.timeframe,
            "feature_artifact_sha256": self.frame.feature_artifact_sha256,
            "input_from_ms": self.frame.input_from_ms, "window_policy": self.frame.window_policy,
            "node_version": self.frame.node_version, "through_sequence": self.frame.through_sequence,
            "journal_hash": self.frame.journal_hash, "durable_available_at_ms": self.frame.durable_available_at_ms,
            "input_cutoff_ms": self.frame.input_cutoff_ms, "feature_ready_at_ms": self.frame.feature_ready_at_ms,
            "published_at_ms": self.published_at_ms, "served_at_ms": current_unix_time(),
            "decision_time_ms": Value::Null, "eligibility": eligibility, "decision": self.decision})
    }
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    request_id: u64,
    symbol: String,
    timeframe: String,
    feature_artifact_sha256: String,
    through_sequence: u64,
    journal_hash: String,
    durable_available_at_ms: u64,
    input_cutoff_ms: u64,
    feature_ready_at_ms: u64,
    window_policy: Value,
    bar_encoding: String,
    node_version: String,
    input_from_ms: u64,
    from_ms: u64,
    #[serde(skip_serializing)]
    bars: Vec<ChartBar>,
    #[serde(skip_serializing)]
    base_request_id: Option<u64>,
    #[serde(skip_serializing)]
    removed: Vec<u64>,
    #[serde(skip_serializing)]
    us_session_ranges: Option<Arc<Value>>,
    decision: Value,
}
/// Keep the display projection in its original JSON form. Materializing and cloning hundreds
/// of thousands of nested Values per publication multiplies allocator retention across threads.
#[derive(Debug, Deserialize, Serialize)]
#[serde(transparent)]
struct ChartBar(Box<serde_json::value::RawValue>);
impl ChartBar {
    fn time(&self) -> Option<u64> {
        self.0
            .get()
            .strip_prefix('[')?
            .split_once(',')?
            .0
            .trim()
            .parse()
            .ok()
    }
    fn same(&self, other: &Self) -> bool {
        self.0.get() == other.0.get()
    }
}
fn encode_publication(header: &Value, bars: &impl Serialize) -> Result<Arc<str>, String> {
    let mut bytes = serde_json::to_vec(header).map_err(|e| e.to_string())?;
    if bytes.pop() != Some(b'}') {
        return Err("feature header must be an object".into());
    }
    bytes.extend_from_slice(b",\"bars\":");
    serde_json::to_writer(&mut bytes, bars).map_err(|e| e.to_string())?;
    bytes.push(b'}');
    Ok(String::from_utf8(bytes).map_err(|e| e.to_string())?.into())
}

#[derive(Serialize)]
struct Request {
    #[serde(skip)]
    scheduled: bool,
    schema_version: u16,
    feature_artifact_sha256: String,
    request_id: u64,
    symbol: String,
    now_ms: u64,
    through_sequence: u64,
    journal_hash: String,
    available_at_ms: u64,
    feed_health: Vec<crate::storage::journal::FeedEvidence>,
    reset: bool,
    from_secs: u64,
    rows: Vec<TotalData>,
    timeframes: Vec<String>,
}
impl FeatureHub {
    pub fn new(symbol: &str) -> Self {
        use ring::rand::SecureRandom;
        let mut entropy = [0u8; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut entropy)
            .expect("feature publisher entropy");
        let epoch = crate::storage::journal::hash(&entropy);
        let views = TIMEFRAMES
            .into_iter()
            .map(|timeframe| {
                let (sender, _) = watch::channel(None);
                (
                    timeframe,
                    View {
                        sender,
                        revision: 0,
                    },
                )
            })
            .collect();
        Self(Arc::new(Inner {
            symbol: symbol.into(),
            epoch,
            input: Mutex::new(Input::default()),
            scheduled: Mutex::new(None),
            views: Mutex::new(views),
        }))
    }
    pub fn commit(&self, rows: Vec<TotalData>, head: CommitHead) {
        let mut input = self.0.input.lock().unwrap();
        assert!(
            head.sequence >= input.head.sequence,
            "feature publication order"
        );
        // A strictly later durable commit seals the slot, including all revisions tied at the cutoff.
        if let Some(cutoff) = last_slot(head.available_at_ms.saturating_sub(1)) {
            if input.head.sequence > 0
                && input.head.available_at_ms <= cutoff
                && head.available_at_ms - cutoff <= MAX_STALE_MS
            {
                input.scheduled = Some(ScheduledInput {
                    cutoff,
                    head: input.head.clone(),
                    rows: input
                        .dirty
                        .iter()
                        .filter_map(|key| input.rows.get(key).cloned())
                        .collect(),
                });
            }
        }
        for row in rows {
            input.dirty.insert(row.candle_open_time_secs);
            input.rows.insert(row.candle_open_time_secs, row);
        }
        while input.rows.len() > PRICE_HISTORY_MINUTES {
            if let Some((time, _)) = input.rows.pop_first() {
                input.dirty.remove(&time);
            }
        }
        if let Some((&latest, _)) = input.rows.last_key_value() {
            let from = latest.saturating_sub((PRICE_HISTORY_MINUTES as u64 - 1) * 60);
            input.rows.retain(|&time, _| time >= from);
            input.dirty.retain(|&time| time >= from);
        }
        input.head = head;
    }
    pub fn subscribe(&self, timeframe: &str) -> Option<watch::Receiver<Option<Arc<Publication>>>> {
        self.0
            .views
            .lock()
            .unwrap()
            .get(timeframe)
            .map(|view| view.sender.subscribe())
    }
    pub fn latest(&self, timeframe: &str) -> Option<Arc<Publication>> {
        self.0
            .views
            .lock()
            .unwrap()
            .get(timeframe)?
            .sender
            .borrow()
            .clone()
            .filter(|p| p.is_fresh())
    }
    pub fn scheduled(&self, cutoff: u64) -> Option<Value> {
        let cached = self.0.scheduled.lock().unwrap();
        let mut envelope = cached
            .as_ref()
            .filter(|p| p["input_cutoff_ms"] == cutoff)?
            .clone();
        envelope["served_at_ms"] = json!(current_unix_time());
        Some(envelope)
    }
    fn request(&self, reset: bool, request_id: u64) -> Request {
        let timeframes = {
            let mut views = self.0.views.lock().unwrap();
            let mut requested = Vec::new();
            for (name, view) in views.iter_mut() {
                if *name == "5m" || view.sender.receiver_count() > 0 {
                    requested.push(name.to_string());
                } else {
                    // A departed chart must not retain a large unused snapshot indefinitely.
                    view.sender.send_replace(None);
                }
            }
            requested
        };
        let mut input = self.0.input.lock().unwrap();
        let pending = input.scheduled.take().filter(|_| !reset);
        let scheduled = pending.is_some();
        let now_ms = pending.as_ref().map_or_else(
            || current_unix_time().max(input.head.available_at_ms),
            |p| p.cutoff,
        );
        let from_secs =
            (now_ms / 60_000 * 60).saturating_sub((PRICE_HISTORY_MINUTES as u64 - 1) * 60);
        let (rows, head) = if let Some(slot) = pending {
            // Preserve the dirty set for the ordinary refresh that follows this barrier.
            (slot.rows, slot.head)
        } else {
            input.rows.retain(|&time, _| time >= from_secs);
            input.dirty.retain(|&time| time >= from_secs);
            let rows = if reset {
                input.rows.values().cloned().collect()
            } else {
                input
                    .dirty
                    .iter()
                    .filter_map(|time| input.rows.get(time).cloned())
                    .collect()
            };
            input.dirty.clear();
            (rows, input.head.clone())
        };
        Request {
            scheduled,
            schema_version: 2,
            feature_artifact_sha256: crate::research::feature_hash(),
            request_id,
            symbol: self.0.symbol.clone(),
            now_ms,
            through_sequence: head.sequence,
            journal_hash: head.checksum,
            available_at_ms: head.available_at_ms,
            feed_health: head.feed_health,
            reset,
            from_secs,
            rows,
            timeframes,
        }
    }
    fn invalidate(&self) {
        self.0.scheduled.lock().unwrap().take();
        for view in self.0.views.lock().unwrap().values() {
            view.sender.send_replace(None);
        }
    }
    fn publish(&self, mut frame: Frame, scheduled: bool) -> Result<(), String> {
        let mut views = self.0.views.lock().unwrap();
        let view = views
            .get_mut(frame.timeframe.as_str())
            .ok_or("invalid feature timeframe")?;
        let previous = view.sender.borrow().clone();
        view.revision += 1;
        let published_at_ms = current_unix_time().max(frame.feature_ready_at_ms);
        let mut snapshot = serde_json::to_value(&frame).map_err(|e| e.to_string())?;
        snapshot.as_object_mut().unwrap().remove("request_id");
        snapshot["type"] = json!("feature_snapshot");
        snapshot["schema_version"] = json!(crate::api::protocol::WS_SCHEMA_VERSION);
        snapshot["feature_schema_version"] = json!(crate::research::FEATURE_SCHEMA);
        snapshot["feature_stream_schema"] = json!(2);
        snapshot["published_at_ms"] = json!(published_at_ms);
        snapshot["publisher_epoch"] = json!(self.0.epoch);
        snapshot["revision"] = json!(view.revision);
        let prior = match frame.base_request_id {
            Some(id) => Some(
                previous
                    .filter(|p| p.frame.request_id == id)
                    .ok_or("feature patch base mismatch")?,
            ),
            None => None,
        };
        let mut bars = prior.as_ref().map_or_else(Arc::default, |p| p.bars.clone());
        let overlays_changed = if frame.us_session_ranges.is_some() {
            prior
                .as_ref()
                .is_none_or(|p| p.frame.us_session_ranges != frame.us_session_ranges)
        } else {
            let base = prior.as_ref().ok_or("missing initial feature overlays")?;
            frame.us_session_ranges = base.frame.us_session_ranges.clone();
            false
        };
        let removed = &frame.removed;
        if !removed.is_empty() {
            let rows = Arc::make_mut(&mut bars);
            for time in removed {
                if rows.remove(time).is_none() {
                    return Err("unknown feature removal".into());
                }
            }
        }
        let mut changes = Vec::new();
        for row in std::mem::take(&mut frame.bars) {
            let time = row.time().ok_or("invalid feature time")?;
            if bars.get(&time).is_some_and(|old| old.same(&row)) {
                continue;
            }
            let row = Arc::new(row);
            Arc::make_mut(&mut bars).insert(time, row.clone());
            if prior.is_some() {
                changes.push(row);
            }
        }
        if bars.len() > PRICE_HISTORY_MINUTES {
            return Err("feature retention exceeded".into());
        }
        let base_revision = prior.as_ref().map(|p| p.revision);
        let publication = Publication {
            revision: view.revision,
            base_revision,
            published_at_ms,
            header: snapshot,
            snapshot: OnceLock::new(),
            bars,
            delta: OnceLock::new(),
            compact_delta: OnceLock::new(),
            changes,
            overlays_changed,
            decision: frame.decision.clone(),
            frame,
        };
        if scheduled && publication.frame.timeframe == "5m" {
            self.0
                .scheduled
                .lock()
                .unwrap()
                .replace(publication.decision_envelope());
        }
        view.sender.send_replace(Some(Arc::new(publication)));
        Ok(())
    }
}

struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Worker {
    async fn start(directory: PathBuf) -> Result<Self, String> {
        let script = tokio::task::spawn_blocking(move || {
            let root = directory
                .join("research/feature-runtime")
                .join(crate::research::feature_hash());
            std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            for (name, bytes) in crate::research::feature_sources() {
                crate::research::immutable_file(&root.join(name), bytes)?;
            }
            Ok::<_, String>(root.join("worker.mjs"))
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut child =
            Command::new(std::env::var_os("TRADING_NODE_BINARY").unwrap_or_else(|| "node".into()))
                .arg("--max-old-space-size=512")
                .arg(script)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::inherit())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("start feature worker: {e}"))?;
        let input = child.stdin.take().ok_or("missing worker input")?;
        let output = BufReader::new(child.stdout.take().ok_or("missing worker output")?);
        Ok(Self {
            child,
            input,
            output,
        })
    }
    async fn calculate(&mut self, request: &Request) -> Result<Vec<Frame>, String> {
        let mut bytes = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_MESSAGE {
            return Err("feature request exceeds limit".into());
        }
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|e| e.to_string())?;
        self.input.flush().await.map_err(|e| e.to_string())?;
        let mut frames = Vec::new();
        for timeframe in &request.timeframes {
            let mut output = Vec::new();
            let length = (&mut self.output)
                .take(MAX_MESSAGE + 1)
                .read_until(b'\n', &mut output)
                .await
                .map_err(|e| e.to_string())?;
            if length == 0 || length as u64 > MAX_MESSAGE || output.last() != Some(&b'\n') {
                return Err("invalid or oversized feature response".into());
            }
            let frame: Frame = serde_json::from_slice(&output)
                .map_err(|e| format!("invalid feature response: {e}"))?;
            if frame.request_id != request.request_id
                || frame.symbol != request.symbol
                || &frame.timeframe != timeframe
                || frame.feature_artifact_sha256 != request.feature_artifact_sha256
                || frame.through_sequence != request.through_sequence
                || frame.journal_hash != request.journal_hash
                || frame.input_cutoff_ms != request.now_ms
                || frame.feature_ready_at_ms < request.now_ms
                || frame.bar_encoding != "display-columns-v4"
                || frame.window_policy
                    != json!({"id":"minute-window-v1","minutes":PRICE_HISTORY_MINUTES,"anchor":"input-cutoff-minute"})
                || frame.durable_available_at_ms != request.available_at_ms
                || frame.input_from_ms != request.from_secs * 1000
                || frame.removed.len() > PRICE_HISTORY_MINUTES
                || frame.removed.windows(2).any(|pair| pair[0] >= pair[1])
                || (frame.base_request_id.is_none() && !frame.removed.is_empty())
                || frame.bars.len() > PRICE_HISTORY_MINUTES
                || frame.bars.iter().any(|bar| bar.time().is_none())
                || frame
                    .bars
                    .windows(2)
                    .any(|pair| pair[0].time() >= pair[1].time())
            {
                return Err("feature response identity or ordering mismatch".into());
            }
            frames.push(frame);
        }
        Ok(frames)
    }
    async fn stop(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

/// Restart only the feature worker; exchange collection and durable inputs remain independent.
pub(crate) async fn run(ctx: Arc<crate::app::market::MarketContext>, directory: PathBuf) {
    let hub = ctx.state.research.features.clone();
    let mut shutdown = ctx.session.shutdown_rx.clone();
    let mut attempt = 0u32;
    while !*shutdown.borrow() {
        let result = run_worker(&ctx, &hub, directory.clone(), &mut shutdown).await;
        hub.invalidate();
        if *shutdown.borrow() {
            break;
        }
        attempt = (attempt + 1).min(5);
        let error = result
            .err()
            .unwrap_or_else(|| "feature worker exited".into());
        ctx.health.update_component(
            "feature_publisher",
            crate::health::HealthStatus::Unhealthy,
            Some(error.clone()),
        );
        metrics::counter!("feature_worker_restarts_total", "symbol" => ctx.binance.symbol.clone())
            .increment(1);
        tracing::error!(%error, symbol = %ctx.binance.symbol, "feature worker unavailable; collection continues");
        tokio::select! {
            _ = crate::app::lifecycle::wait_for_shutdown(&mut shutdown) => break,
            _ = tokio::time::sleep(Duration::from_secs(1u64 << (attempt - 1))) => {}
        }
    }
}
async fn run_worker(
    ctx: &crate::app::market::MarketContext,
    hub: &FeatureHub,
    directory: PathBuf,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let mut worker = Worker::start(directory).await?;
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut request_id = 0;
    let result = loop {
        tokio::select! {
            _ = crate::app::lifecycle::wait_for_shutdown(shutdown) => break Ok(()),
            _ = interval.tick() => {}
        }
        request_id += 1;
        let request = hub.request(request_id == 1, request_id);
        let started = std::time::Instant::now();
        let result = tokio::select! {
            _ = crate::app::lifecycle::wait_for_shutdown(shutdown) => break Ok(()),
            result = tokio::time::timeout(Duration::from_secs(10), worker.calculate(&request)) => result.map_err(|_| "feature worker timed out".to_string()).and_then(|result| result),
        };
        let frames = match result {
            Ok(frames) => frames,
            Err(error) => break Err(error),
        };
        let publish_hub = hub.clone();
        let scheduled = request.scheduled;
        let published = tokio::task::spawn_blocking(move || {
            for frame in frames {
                publish_hub.publish(frame, scheduled)?;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        if let Err(error) = published {
            break Err(error);
        }
        metrics::histogram!("feature_publish_seconds", "symbol" => ctx.binance.symbol.clone())
            .record(started.elapsed().as_secs_f64());
        ctx.health.update_component(
            "feature_publisher",
            crate::health::HealthStatus::Healthy,
            Some(format!(
                "committed minute sequence {}",
                request.through_sequence
            )),
        );
    };
    worker.stop().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(time: u64, price: f64) -> TotalData {
        serde_json::from_value(json!({"candle_open_time":time,"current_time":time*1000,
            "candle":{"open":price,"high":price,"low":price,"close":price,"volume":1},
            "open_interest":0,"cumulative_perp_volume_delta":0,"cumulative_spot_volume_delta":0}))
        .unwrap()
    }
    #[test]
    fn compact_rows_keep_exact_worker_numbers_and_delta_identity() {
        let raw = "[60000,1.2345678901234567,2,1,1.2345678901234567,0,null,null,null,0,0,null,null,null,null]";
        let bar: ChartBar = serde_json::from_str(raw).unwrap();
        assert_eq!(bar.time(), Some(60000));
        let identical: ChartBar = serde_json::from_str(raw).unwrap();
        assert!(bar.same(&identical));
        let encoded =
            encode_publication(&json!({"type":"feature_snapshot","revision":1}), &vec![bar])
                .unwrap();
        assert!(encoded.contains(raw));
        let value: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(value["bars"].as_array().unwrap().len(), 1);
        assert_eq!(value["revision"], 1);
        for malformed in ["{}", "[null]", "[-1,0]", "[1.5,0]"] {
            let bar: ChartBar = serde_json::from_str(malformed).unwrap();
            assert!(bar.time().is_none());
        }
    }
    #[test]
    fn inputs_coalesce_corrections_and_only_requested_views_are_computed() {
        let hub = FeatureHub::new("BTCUSDT");
        let head = CommitHead {
            sequence: 1,
            available_at_ms: 100,
            checksum: "one".into(),
            feed_health: Vec::new(),
        };
        let now = current_unix_time() / 60_000 * 60;
        hub.commit(vec![row(now - 60, 100.), row(now, 100.)], head.clone());
        hub.commit(vec![row(now - 60, 200.)], head);
        let subscription = hub.subscribe("1m").unwrap();
        let request = hub.request(false, 1);
        assert_eq!(request.rows.len(), 2);
        assert_eq!(request.rows[0].candle.close, 200.);
        assert_eq!(request.timeframes, vec!["1m", "5m"]);
        assert!(hub.request(false, 2).rows.is_empty());
        drop(subscription);
        assert_eq!(hub.request(false, 3).timeframes, vec!["5m"]);
        assert_eq!(hub.request(true, 4).rows.len(), 2);
    }
    #[tokio::test]
    async fn scheduled_decision_keeps_last_tied_commit_and_excludes_later_correction() {
        let directory = tempfile::tempdir().unwrap();
        let hub = FeatureHub::new("BTCUSDT");
        let cutoff = last_slot(current_unix_time()).unwrap();
        let t = cutoff / 300000 * 300 - 60;
        let head = |sequence, at| CommitHead {
            sequence,
            available_at_ms: at,
            checksum: sequence.to_string(),
            feed_health: vec![],
        };
        hub.commit(vec![row(t, 100.)], head(1, cutoff - 20));
        let mut worker = Worker::start(directory.path().into()).await.unwrap();
        for frame in worker.calculate(&hub.request(true, 1)).await.unwrap() {
            hub.publish(frame, false).unwrap();
        }
        hub.commit(vec![row(t, 110.)], head(2, cutoff));
        hub.commit(vec![row(t, 120.)], head(3, cutoff));
        hub.commit(vec![row(t, 999.)], head(4, cutoff + 1));
        let request = hub.request(false, 2);
        assert!(request.scheduled);
        assert_eq!(request.now_ms, cutoff);
        for frame in worker.calculate(&request).await.unwrap() {
            hub.publish(frame, true).unwrap();
        }
        let saved = hub.scheduled(cutoff).unwrap();
        assert_eq!(saved["through_sequence"], 3);
        assert_eq!(saved["decision"]["features"]["close"], 120.);
        assert!(hub.scheduled(cutoff + 300000).is_none());
        for frame in worker.calculate(&hub.request(false, 3)).await.unwrap() {
            hub.publish(frame, false).unwrap();
        }
        assert_eq!(
            hub.latest("5m").unwrap().decision["features"]["close"],
            999.
        );
        assert_eq!(
            hub.scheduled(cutoff).unwrap()["decision"],
            saved["decision"]
        );
        worker.stop().await;
    }

    #[tokio::test]
    async fn committed_worker_outputs_recover_after_a_crash_and_coalesced_delivery() {
        let directory = tempfile::tempdir().unwrap();
        let research = crate::research::Research::open(directory.path(), "BTCUSDT").unwrap();
        let hub = &research.features;
        let time = current_unix_time() / 300_000 * 300 - 600;
        research
            .commit(vec![row(time, 100.), row(time + 300, 200.)], "test")
            .await
            .unwrap();
        let subscription = hub.subscribe("1m").unwrap();
        let mut worker = Worker::start(directory.path().into()).await.unwrap();
        let request = hub.request(true, 1);
        let frames = worker.calculate(&request).await.unwrap();
        for frame in frames {
            hub.publish(frame, false).unwrap();
        }
        let first = subscription.borrow().clone().unwrap();
        assert_eq!(
            first.frame.through_sequence,
            research.minutes.committed_sequence()
        );
        assert_eq!(
            first.frame.journal_hash,
            research.minutes.committed_head().checksum
        );
        assert_eq!(
            serde_json::from_str::<Value>(first.bars.first_key_value().unwrap().1 .0.get())
                .unwrap()[4],
            100.
        );
        assert!(first.base_revision.is_none());
        research
            .commit(vec![row(time, 300.)], "correction")
            .await
            .unwrap();
        let request = hub.request(false, 2);
        assert_eq!(request.rows.len(), 1);
        for frame in worker.calculate(&request).await.unwrap() {
            hub.publish(frame, false).unwrap();
        }
        let corrected = subscription.borrow().clone().unwrap();
        assert_eq!(corrected.base_revision, Some(first.revision));
        assert!(corrected.snapshot.get().is_none());
        let recovered: Value =
            serde_json::from_str(corrected.message_since(Some(0), true)).unwrap();
        assert_eq!(recovered["type"], "feature_snapshot");
        assert_eq!(recovered["bars"].as_array().unwrap().len(), 2);
        assert_eq!(
            corrected.message_since(None, false),
            corrected.snapshot.get().unwrap().as_ref()
        );
        assert_eq!(
            serde_json::from_str::<Value>(corrected.bars.first_key_value().unwrap().1 .0.get())
                .unwrap()[4],
            300.
        );
        let patch: Value =
            serde_json::from_str(corrected.message_since(Some(first.revision), false)).unwrap();
        // A main-chart price correction with no venue band inputs changes only its own bar.
        assert_eq!(patch["bars"].as_array().unwrap().len(), 1);
        for frame in worker.calculate(&hub.request(false, 3)).await.unwrap() {
            assert!(frame.bars.is_empty());
            hub.publish(frame, false).unwrap();
        }
        let heartbeat = subscription.borrow().clone().unwrap();
        assert!(Arc::ptr_eq(&heartbeat.bars, &corrected.bars));
        assert!(heartbeat.snapshot.get().is_none());
        let compact: Value =
            serde_json::from_str(heartbeat.message_since(Some(corrected.revision), true)).unwrap();
        assert_eq!(compact["overlays_unchanged"], true);
        assert!(compact.get("us_session_ranges").is_none());
        let legacy: Value =
            serde_json::from_str(heartbeat.message_since(Some(corrected.revision), false)).unwrap();
        assert!(legacy["us_session_ranges"].is_array());
        assert_eq!(compact["bars"], json!([]));
        let previous_decision = corrected.decision.clone();
        worker.child.kill().await.unwrap();
        assert!(worker.calculate(&hub.request(false, 4)).await.is_err());
        worker.stop().await;
        hub.invalidate();
        assert!(hub.latest("1m").is_none());
        // A newly committed input survives a failed worker and is part of the reset seed.
        research
            .commit(vec![row(time + 360, 400.)], "after_crash")
            .await
            .unwrap();
        let mut worker = Worker::start(directory.path().into()).await.unwrap();
        let seed = hub.request(true, 1);
        assert_eq!(seed.rows.len(), 3);
        for frame in worker.calculate(&seed).await.unwrap() {
            hub.publish(frame, false).unwrap();
        }
        let restored = subscription.borrow().clone().unwrap();
        assert!(restored.revision > corrected.revision);
        assert!(restored.base_revision.is_none()); // forces a full snapshot for every client
        assert_eq!(restored.bars.len(), 3);
        assert_eq!(corrected.decision, previous_decision); // published decisions remain immutable
        worker.stop().await;
    }
}
