use super::{
    engine::{decimal, Event, Input, Result},
    journal::Journal,
    Hub,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::{
    sync::{mpsc, watch},
    time::{timeout, Duration},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub(super) fn parse(value: &Value, received_ns: u64, snapshot: bool) -> Result<Input> {
    let data = value.get("data").unwrap_or(value);
    let number = |key: &str| {
        data.get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("missing book {key}"))
    };
    if !snapshot && data.get("s").and_then(Value::as_str) != Some("BTCUSDT") {
        return Err("wrong book symbol".into());
    }
    let levels = |key: &str| -> Result<Vec<(i64, i64)>> {
        let rows = data
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("missing {key}"))?;
        if rows.len() > 10_000 {
            return Err("too many book levels".into());
        }
        rows.iter()
            .map(|row| {
                let p = row.get(0).and_then(Value::as_str).ok_or("missing price")?;
                let q = row
                    .get(1)
                    .and_then(Value::as_str)
                    .ok_or("missing quantity")?;
                Ok((decimal(p)?, decimal(q)?))
            })
            .collect()
    };
    let event = if snapshot {
        Event::Snapshot {
            id: number("lastUpdateId")?,
            bids: levels("bids")?,
            asks: levels("asks")?,
        }
    } else {
        Event::Update {
            first: number("U")?,
            last: number("u")?,
            previous: number("pu")?,
            bids: levels("b")?,
            asks: levels("a")?,
        }
    };
    Ok(Input {
        received_ns,
        usable_after_ns: None,
        exchange_ms: number("E")?,
        transaction_ms: data.get("T").and_then(Value::as_u64),
        event,
    })
}
fn gap(reason: String) -> Input {
    Input {
        received_ns: super::now_ns(),
        usable_after_ns: None,
        exchange_ms: super::now_ms(),
        transaction_ms: None,
        event: Event::Gap { reason },
    }
}

pub async fn run(hub: Hub, mut shutdown: watch::Receiver<bool>) {
    if !hub.config.enabled || hub.symbol != "BTCUSDT" {
        hub.error("book collection disabled for this market".into());
        return;
    }
    let (tx, rx) = mpsc::channel::<Input>(2048);
    let (resync_tx, mut resync_rx) = mpsc::channel::<String>(1);
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let writer_hub = hub.clone();
    let mut writer = tokio::spawn(async move { writer(writer_hub, rx, resync_tx, ready_tx).await });
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            hub.error(e.to_string());
            return;
        }
    };
    if ready_rx.await.is_err() {
        hub.error(format!("book writer startup failed: {:?}", writer.await));
        return;
    }
    let mut backoff = 1u64;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let connected = std::time::Instant::now();
        let outcome = tokio::select! {
            _=shutdown.changed()=>break,
            result=&mut writer=>{hub.error(format!("book recorder stopped: {result:?}"));return},
            result=session(&hub,&client,&tx)=>result,
            Some(reason)=resync_rx.recv()=>Err(reason),
        };
        let reason = outcome.err().unwrap_or_else(|| "book stream closed".into());
        hub.error(reason.clone());
        tracing::warn!(event="orderbook.reconnect",%reason,backoff,"order-book feed unavailable; resynchronizing");
        if tx.send(gap(reason)).await.is_err() {
            break;
        }
        if connected.elapsed() > Duration::from_secs(60) {
            backoff = 1
        }
        tokio::select! {_=shutdown.changed()=>break,_=tokio::time::sleep(Duration::from_secs(backoff))=>{}}
        backoff = (backoff * 2).min(60);
    }
    hub.error("book collector stopped".into());
    let _ = tx.send(gap("collector shutdown".into())).await;
    drop(tx);
    if let Ok(Err(e)) = writer.await {
        hub.error(e);
    }
}
async fn session(hub: &Hub, client: &reqwest::Client, tx: &mpsc::Sender<Input>) -> Result<()> {
    let (ws, _) = timeout(
        Duration::from_secs(15),
        connect_async(&hub.config.websocket_url),
    )
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let (mut sink, mut stream) = ws.split();
    // Start receiving before fetching REST. Bound the bootstrap buffer; overflow restarts the session.
    let snapshot = async {
        let response = client
            .get(&hub.config.snapshot_url)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        let value: Value = response.json().await.map_err(|e| e.to_string())?;
        parse(&value, super::now_ns(), true)
    };
    tokio::pin!(snapshot);
    let mut buffered = Vec::new();
    let initial = loop {
        tokio::select! {
            result=&mut snapshot=>break result?,
            frame=stream.next()=>{
                match frame.ok_or("book socket closed during snapshot")?.map_err(|e|e.to_string())? {
                    Message::Text(text)=>{let value:Value=serde_json::from_str(&text).map_err(|e|e.to_string())?;buffered.push(parse(&value,super::now_ns(),false)?);if buffered.len()>2048{return Err("snapshot buffer overflow".into())}},
                    Message::Ping(p)=>sink.send(Message::Pong(p)).await.map_err(|e|e.to_string())?,
                    Message::Close(_)=>return Err("book socket closed".into()),_=>{}
                }
            }
        }
    };
    let id = match initial.event {
        Event::Snapshot { id, .. } => id,
        _ => unreachable!(),
    };
    let initial_time = initial.received_ns;
    tx.try_send(initial)
        .map_err(|_| "book writer queue overflow")?;
    let mut previous = id;
    let mut bridged = false;
    for mut event in buffered {
        let Event::Update {
            first,
            last,
            previous: pu,
            ..
        } = event.event
        else {
            continue;
        };
        if last < id || (bridged && last <= previous) {
            continue;
        }
        if (!bridged && !((first <= id && id <= last) || pu == id)) || (bridged && pu != previous) {
            return Err("bootstrap sequence gap".into());
        }
        // Buffered events become usable only after the REST snapshot has arrived.
        event.usable_after_ns = Some(initial_time);
        previous = last;
        bridged = true;
        tx.try_send(event)
            .map_err(|_| "book writer queue overflow")?;
        hub.state.lock().unwrap().transport_error = None;
    }
    loop {
        // Timeout is connection scoped and measures actual book messages, not pongs.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let event = loop {
            let frame = tokio::time::timeout_at(deadline, stream.next())
                .await
                .map_err(|_| "book input timeout")?
                .ok_or("book socket closed")?
                .map_err(|e| e.to_string())?;
            match frame {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                    break parse(&value, super::now_ns(), false)?;
                }
                Message::Ping(p) => sink
                    .send(Message::Pong(p))
                    .await
                    .map_err(|e| e.to_string())?,
                Message::Close(_) => return Err("book socket closed".into()),
                _ => {}
            }
        };
        if let Event::Update {
            first,
            last,
            previous: pu,
            ..
        } = event.event
        {
            if last <= previous {
                continue;
            }
            if (!bridged && !((first <= id && id <= last) || pu == id))
                || (bridged && pu != previous)
            {
                return Err("live sequence gap".into());
            }
            previous = last;
            bridged = true;
        }
        if event.time().abs_diff(event.exchange_ms) > super::engine::STALE_MS {
            return Err("exchange book is stale or local clock is skewed".into());
        }
        tx.try_send(event)
            .map_err(|_| "book writer queue overflow")?;
        hub.state.lock().unwrap().transport_error = None;
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Checkpoint {
    artifact: String,
    receipt: Option<super::journal::Receipt>,
    engine: super::engine::Engine,
    sources: std::collections::BTreeMap<u64, String>,
}
async fn writer(
    hub: Hub,
    mut rx: mpsc::Receiver<Input>,
    resync: mpsc::Sender<String>,
    ready: tokio::sync::oneshot::Sender<()>,
) -> Result<()> {
    let dir = hub.dir.join("live");
    let startup_hub = hub.clone();
    let mut journal = tokio::task::spawn_blocking(move || restore(&startup_hub, &dir))
        .await
        .map_err(|e| e.to_string())??;
    let _ = ready.send(());
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut batch = Vec::new();
    let mut closed = false;
    let mut checkpoint_at = 0;
    loop {
        tokio::select! {event=rx.recv()=>match event{Some(e)=>{batch.push(e);if batch.len()<256 {continue}},None=>closed=true},_=tick.tick()=>{}}
        if !batch.is_empty() {
            let inputs = std::mem::take(&mut batch);
            let h = hub.clone();
            let checkpoint = super::now_ms().saturating_sub(checkpoint_at) >= 60_000 || closed;
            let resync = resync.clone();
            journal = tokio::task::spawn_blocking(move || {
                let receipt = journal.append(&inputs)?;
                let rows = {
                    let mut state = h.state.lock().unwrap();
                    let super::State { scheduled, engine, receipt: previous, .. } = &mut *state;
                    scheduled.before(receipt.durable_available_at_ms, engine, previous.as_ref());
                    for input in &inputs {
                        if let Err(error) = state.engine.apply(input) {
                            let _ = resync.try_send(error.clone());
                            state.error = Some(error);
                        }
                    }
                    state.engine.advance(inputs.last().unwrap().time());
                    state.error = if state.engine.synchronized {
                        None
                    } else {
                        Some(state.engine.reason.clone())
                    };
                    if let Some(health) = &h.health {
                        let ready = state.engine.features(super::now_ms());
                        health.update_component(
                            "orderbook",
                            if ready.synchronized && state.transport_error.is_none() {
                                crate::health::HealthStatus::Healthy
                            } else {
                                crate::health::HealthStatus::Degraded
                            },
                            Some(ready.reason),
                        );
                    }
                    state.sources.retain(|time, _| {
                        *time >= super::now_ms().saturating_sub(super::engine::RETENTION_MS)
                    });
                    state.receipt = Some(receipt);
                    state.revision += 1;
                    state.published_at_ms = super::now_ms();
                    if checkpoint {
                        Some(Checkpoint {
                            artifact: super::artifact().into(),
                            receipt: state.receipt.clone(),
                            engine: state.engine.clone(),
                            sources: state.sources.clone(),
                        })
                    } else {
                        None
                    }
                };
                if let Some(rows) = rows {
                    let payload=serde_json::to_string(&rows).map_err(|e|e.to_string())?;
                    super::archive::atomic_json(&h.dir.join("chart-checkpoint.json"), &serde_json::json!({"sha256":super::journal::hash(payload.as_bytes()),"payload":payload}))?;
                }
                Ok::<_, String>(journal)
            })
            .await
            .map_err(|e| e.to_string())??;
            if checkpoint {
                checkpoint_at = super::now_ms()
            }
        }
        if closed {
            break;
        }
    }
    Ok(())
}

fn restore(hub: &Hub, directory: &std::path::Path) -> Result<Journal> {
    let mut journal = Journal::open(directory)?;
    journal.set_capture(&serde_json::json!({
        "schema":super::engine::SCHEMA,"artifact_sha256":super::artifact(),"symbol":"BTCUSDT","venue":"binance","market":"perpetual",
        "websocket":hub.config.websocket_url,"snapshot":hub.config.snapshot_url,"started_at_ms":super::now_ms(),"price_quantity_scale":super::engine::SCALE
    }))?;
    let checkpoint = hub.dir.join("chart-checkpoint.json");
    if checkpoint.exists() {
        let file = std::fs::File::open(&checkpoint).map_err(|e| e.to_string())?;
        let envelope: serde_json::Value =
            serde_json::from_reader(file).map_err(|e| e.to_string())?;
        let payload = envelope["payload"]
            .as_str()
            .ok_or("missing checkpoint payload")?;
        if envelope["sha256"].as_str() != Some(super::journal::hash(payload.as_bytes()).as_str()) {
            return Err("book checkpoint checksum mismatch".into());
        }
        let saved: Checkpoint = serde_json::from_str(payload).map_err(|e| e.to_string())?;
        if saved.artifact != super::artifact() {
            return Err("book checkpoint engine artifact changed; archive the old book directory and import a newly versioned dataset".into());
        }
        let mut state = hub.state.lock().unwrap();
        state.engine = saved.engine;
        state.receipt = saved.receipt;
        state.sources = saved.sources;
    }
    {
        let mut state = hub.state.lock().unwrap();
        let after = state.receipt.clone();
        super::journal::replay_after(directory, after.as_ref(), |receipt, input| {
            let _ = state.engine.apply(&input);
            state.receipt = Some(receipt.clone());
            Ok(())
        })?;
        let restart = gap("process restart".into());
        let receipt = journal.append(std::slice::from_ref(&restart))?;
        state.engine.apply(&restart)?;
        state.receipt = Some(receipt);
    }
    super::archive::load_selected(hub)?;
    Ok(journal)
}
