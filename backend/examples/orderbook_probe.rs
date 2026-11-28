//! Isolated real-exchange qualification. No production ports, charts or trade journals are touched.
use backend::orderbook::{Config, Hub};
use std::{path::PathBuf, time::Duration};
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let directory = PathBuf::from(
        args.get(1)
            .ok_or("usage: orderbook_probe DIRECTORY SECONDS")?,
    );
    let seconds: u64 = args.get(2).ok_or("missing duration")?.parse()?;
    if !(35..=3600).contains(&seconds) {
        return Err("duration must be 35..3600 seconds".into());
    }
    let hub = Hub::new(&directory, "BTCUSDT", Config::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(axum::serve(listener, hub.clone().router()).into_future());
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let collector = tokio::spawn(hub.run(shutdown));
    let client = reqwest::Client::new();
    let mut samples = Vec::new();
    let mut cursor: Option<(String, u64, u64)> = None;
    for _ in 0..seconds {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut url = format!("http://{address}/orderbook?timeframe=1m");
        if let Some((epoch, revision, from)) = &cursor {
            url += &format!("&epoch={epoch}&revision={revision}&from={from}");
        }
        let bytes = client.get(url).send().await?.bytes().await?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        cursor = Some((
            value["epoch"].as_str().unwrap().into(),
            value["revision"].as_u64().unwrap(),
            value["features"]["input_received_ms"]
                .as_u64()
                .unwrap()
                .saturating_sub(60_000),
        ));
        samples.push(serde_json::json!({"sampled_at_ms":backend::orderbook::now_ms(),"payload_bytes":bytes.len(),"publication":value}));
    }
    stop.send_replace(true);
    collector.await?;
    server.abort();
    let eligible = samples
        .iter()
        .filter(|s| s["publication"]["eligible"] == true)
        .count();
    let output = directory.join("probe.json");
    std::fs::write(
        &output,
        serde_json::to_vec_pretty(
            &serde_json::json!({"artifact_sha256":backend::orderbook::artifact(),"duration_seconds":seconds,"eligible_samples":eligible,"samples":samples}),
        )?,
    )?;
    println!(
        "{}",
        serde_json::json!({"report":output,"eligible_samples":eligible,"seconds":seconds})
    );
    if eligible == 0 {
        return Err("no eligible live book publications observed".into());
    }
    Ok(())
}
use std::future::IntoFuture;
