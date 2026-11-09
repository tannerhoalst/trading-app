use super::*;
use std::io::{Cursor, Write};

const UTC_DAY: u64 = 1_793_491_200_000; // 2026-11-01 UTC
const BYBIT_PERP: usize = 5;
const BYBIT_SPOT: usize = 6;
const OKX_PERP: usize = 10;
const OKX_SPOT: usize = 11;
const PERP_HEADER: &str = "timestamp,symbol,side,size,price,tickDirection,trdMatchID,grossValue,homeNotional,foreignNotional,RPI\n";
const SPOT_HEADER: &str = "id,timestamp,price,volume,side,rpi\n";
const OKX_HEADER: &str = "instrument_name,trade_id,side,price,size,created_time,source\n";

fn parse(text: &str, source: usize, start: u64, unit: f64) -> Result<BTreeMap<u64, FileSummary>> {
    decode::csv(
        text.as_bytes(),
        source,
        start,
        unit,
        Instrument::Ethena,
        &AtomicBool::new(false),
    )
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn zip(text: &str, name: &str) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    writer.write_all(text.as_bytes()).unwrap();
    writer.finish().unwrap().into_inner()
}

#[test]
fn bybit_formats_preserve_event_time_side_counts_and_quote_volume() {
    let text = format!("{PERP_HEADER}1793491200.018999,ENAUSDT,Sell,32,0.18847,MinusTick,a,0,32,0,0\n1793491200.2582,ENAUSDT,Buy,139,0.18848,PlusTick,b,0,139,0,0\n1793491260,ENAUSDT,Buy,2,0.18850,PlusTick,c,0,2,0,0\n");
    let hours = parse(&text, BYBIT_PERP, UTC_DAY, 1.0).unwrap();
    let file = &hours[&UTC_DAY];
    assert_eq!(file.provider, Provider::BybitArchive);
    assert_eq!(file.observations, 3);
    let minute = &file.minutes[&UTC_DAY];
    assert_eq!(minute.trade_count, Some(2));
    assert!((minute.volume - (32.0 * 0.18847 + 139.0 * 0.18848)).abs() < 1e-10);
    assert!((minute.delta - (139.0 * 0.18848 - 32.0 * 0.18847)).abs() < 1e-10);
    assert_eq!(minute.price.unwrap().time, UTC_DAY + 258);
    assert_eq!(minute.price_range, Some([0.18847, 0.18848]));
    let text = format!(
        "{SPOT_HEADER}1,1793491200240,0.18859,69.7,buy,0\n2,1793491200240,0.18859,70.8,sell,0\n"
    );
    let hours = parse(&text, BYBIT_SPOT, UTC_DAY, 1.0).unwrap();
    let minute = &hours[&UTC_DAY].minutes[&UTC_DAY];
    assert_eq!(minute.trade_count, Some(2));
    assert!((minute.delta - (69.7 - 70.8) * 0.18859).abs() < 1e-10);
}

#[test]
fn okx_day_boundaries_and_contract_sizes_are_explicit() {
    let start = UTC_DAY - 8 * HOUR;
    assert_eq!(day_start(UTC_DAY, 2), start);
    assert_eq!(day_start(start + DAY - 1, 2), start);
    assert_eq!(day_start(start + DAY, 2), start + DAY);
    assert_eq!(date(start, 2), "2026-11-01");
    assert_eq!(day_start(UTC_DAY, 1), UTC_DAY);
    let text = format!(
        "{OKX_HEADER}ENA-USDT-SWAP,100,buy,0.2,3,{start},0\nENA-USDT-SWAP,101,sell,0.2,2,{},0\n",
        start + DAY - 1
    );
    let hours = parse(&text, OKX_PERP, start, 10.0).unwrap();
    assert_eq!(hours.len(), 2);
    assert_eq!(hours[&start].minutes[&start].volume, 6.0);
    assert_eq!(
        hours[&(start + 23 * HOUR)].minutes[&(start + DAY - MINUTE)].delta,
        -4.0
    );
    let text = text.replace("ENA-USDT-SWAP", "ENA-USDT");
    let spot = parse(&text, OKX_SPOT, start, 1.0).unwrap();
    assert!((spot[&start].minutes[&start].volume - 0.6).abs() < 1e-10);
    assert!(parse(&text, OKX_SPOT, start, 10.0).is_err());
    assert!(parse(
        &text.replace(&start.to_string(), &(start - 1).to_string()),
        OKX_SPOT,
        start,
        1.0
    )
    .is_err());
    assert!(parse(
        &text.replace(&(start + DAY - 1).to_string(), &(start + DAY).to_string()),
        OKX_SPOT,
        start,
        1.0
    )
    .is_err());
}

#[test]
fn duplicates_are_idempotent_and_conflicts_or_hour_replays_reject_the_day() {
    let row = "1,1793491200240,0.2,10,buy,0\n";
    let text = format!("{SPOT_HEADER}{row}{row}");
    assert_eq!(
        parse(&text, BYBIT_SPOT, UTC_DAY, 1.0).unwrap()[&UTC_DAY].observations,
        1
    );
    let conflict = format!("{SPOT_HEADER}{row}1,1793491200240,0.2,11,buy,0\n");
    assert!(parse(&conflict, BYBIT_SPOT, UTC_DAY, 1.0)
        .unwrap_err()
        .contains("conflicting"));
    let replay = format!(
        "{SPOT_HEADER}1,{},0.2,10,buy,0\n2,{},0.2,10,buy,0\n",
        UTC_DAY + HOUR,
        UTC_DAY
    );
    assert!(parse(&replay, BYBIT_SPOT, UTC_DAY, 1.0).is_err());
    let cross_hour_id = format!("{SPOT_HEADER}{row}1,{},0.2,10,buy,0\n", UTC_DAY + HOUR);
    assert!(parse(&cross_hour_id, BYBIT_SPOT, UTC_DAY, 1.0).is_err());
}

#[test]
fn malformed_rows_never_produce_partial_summaries() {
    let valid = "1,1793491200240,0.2,10,buy,0\n";
    for bad in [
        "2,1793491200250,NaN,10,buy,0\n",
        "2,1793491200250,0.2,inf,buy,0\n",
        "2,1793491200250,0.2,-1,buy,0\n",
        "2,1793491200250,0.2,10,unknown,0\n",
        "2,1793491200,0.2,10,buy,0\n",
        "2,1793491200250000,0.2,10,buy,0\n",
        "2,1793491200250,0.2\n",
        "2,1793491200250,0.2,10,buy,0,extra\n",
    ] {
        assert!(
            parse(
                &format!("{SPOT_HEADER}{valid}{bad}"),
                BYBIT_SPOT,
                UTC_DAY,
                1.0
            )
            .is_err(),
            "accepted {bad}"
        );
    }
    let wrong_symbol = format!("{PERP_HEADER}1793491200,OTHER,Buy,10,0.2,PlusTick,a,0,10,2,0\n");
    assert!(parse(&wrong_symbol, BYBIT_PERP, UTC_DAY, 1.0).is_err());
    assert!(parse(
        &SPOT_HEADER.replace("volume", "quantity"),
        BYBIT_SPOT,
        UTC_DAY,
        1.0
    )
    .is_err());
    let oversized = format!(
        "{SPOT_HEADER}{},1793491200240,0.2,10,buy,0\n",
        "1".repeat(5000)
    );
    assert!(parse(&oversized, BYBIT_SPOT, UTC_DAY, 1.0).is_err());
    let multiline = format!(
        "{SPOT_HEADER}\"{}\",1793491200240,0.2,10,buy,0\n",
        "a\n".repeat(3000)
    );
    assert!(parse(&multiline, BYBIT_SPOT, UTC_DAY, 1.0).is_err());
    assert!(parse(SPOT_HEADER, BYBIT_SPOT, UTC_DAY, 1.0)
        .unwrap()
        .is_empty());
}

#[test]
fn gzip_zip_integrity_and_legacy_okx_headers_are_validated() {
    let text = format!("{SPOT_HEADER}1,1793491200240,0.2,10,buy,0\n");
    let mut bytes = gzip(&text);
    let flag = AtomicBool::new(false);
    assert!(
        decode::compressed(&bytes, BYBIT_SPOT, UTC_DAY, 1.0, Instrument::Ethena, &flag).is_ok()
    );
    bytes.truncate(bytes.len() - 4);
    assert!(
        decode::compressed(&bytes, BYBIT_SPOT, UTC_DAY, 1.0, Instrument::Ethena, &flag).is_err()
    );
    let start = UTC_DAY - 8 * HOUR;
    let text = format!("合约名称(instrument_name),交易ID(trade_id),方向(side),价格(price),数量(size),时间(created_time),source\nENA-USDT-SWAP,1,buy,0.2,1,{UTC_DAY},0\n");
    let bytes = zip(&text, "ENA-USDT-SWAP-trades-2026-11-01.csv");
    decode::compressed(&bytes, OKX_PERP, start, 10.0, Instrument::Ethena, &flag).unwrap();
    let mut corrupt = bytes.clone();
    let index = corrupt.windows(3).position(|w| w == b"0.2").unwrap();
    corrupt[index + 2] = b'3'; // Still valid CSV; only the ZIP CRC reveals corruption.
    assert!(
        decode::compressed(&corrupt, OKX_PERP, start, 10.0, Instrument::Ethena, &flag).is_err()
    );
    let wrong = zip(&text, "OTHER-trades-2026-11-01.csv");
    assert!(decode::compressed(&wrong, OKX_PERP, start, 10.0, Instrument::Ethena, &flag).is_err());
    flag.store(true, Ordering::Relaxed);
    assert!(decode::compressed(&bytes, OKX_PERP, start, 10.0, Instrument::Ethena, &flag).is_err());
}

#[test]
fn okx_discovery_requires_exact_instrument_date_and_trusted_url() {
    let spec = sources()[OKX_PERP];
    let start = UTC_DAY - 8 * HOUR;
    let filename = "ENA-USDT-SWAP-trades-2026-11-01.zip";
    let url = format!(
        "https://static.okx.com/cdn/okex/traderecords/trades/daily/20261101/{filename}?v=1001"
    );
    let mut response = serde_json::json!({"code":"0","data":[{"dateAggrType":"daily","details":[{
        "instType":"SWAP","instId":"","instFamily":"ENA-USDT","groupDetails":[{"filename":filename,"url":url}]
    }]}]});
    let parse = |v: &serde_json::Value| {
        okx_url(
            &serde_json::to_vec(v).unwrap(),
            spec,
            Instrument::Ethena,
            start,
        )
    };
    assert_eq!(parse(&response).unwrap().unwrap().as_str(), url);
    let query = okx_query(spec, Instrument::Ethena, start);
    let pairs: HashMap<_, _> = query.query_pairs().collect();
    assert_eq!(pairs["begin"], pairs["end"]);
    assert_eq!(pairs["instFamilyList"], "ENA-USDT");
    response["data"][0]["details"][0]["groupDetails"][0]["url"] =
        serde_json::json!("https://untrusted.example/file.zip");
    assert!(parse(&response).is_err());
    response["data"][0]["details"][0]["groupDetails"] = serde_json::json!([]);
    assert!(parse(&response).unwrap().is_none());
    response["code"] = serde_json::json!("50011");
    assert!(parse(&response).is_err());
}

#[tokio::test]
async fn official_http_distinguishes_missing_failed_oversized_and_retryable() {
    use std::sync::atomic::AtomicUsize;
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let app = axum::Router::new()
        .route(
            "/missing",
            axum::routing::get(|| async { axum::http::StatusCode::NOT_FOUND }),
        )
        .route(
            "/forbidden",
            axum::routing::get(|| async { axum::http::StatusCode::FORBIDDEN }),
        )
        .route("/large", axum::routing::get(|| async { "too many bytes" }))
        .route(
            "/retry",
            axum::routing::get(move || {
                let first = count.fetch_add(1, Ordering::SeqCst) == 0;
                async move {
                    if first {
                        (
                            axum::http::StatusCode::TOO_MANY_REQUESTS,
                            [("retry-after", "1")],
                            "",
                        )
                    } else {
                        (axum::http::StatusCode::OK, [("retry-after", "1")], "ok")
                    }
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = |path| format!("http://{address}/{path}").parse().unwrap();
    assert!(get(&client, url("missing"), 1, 10, None)
        .await
        .unwrap()
        .is_none());
    assert!(get(&client, url("forbidden"), 1, 10, None).await.is_err());
    assert!(get(&client, url("large"), 1, 10, None).await.is_err());
    assert_eq!(
        get(&client, url("retry"), 1, 10, None)
            .await
            .unwrap()
            .unwrap(),
        b"ok"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn daily_cache_reuses_successes_and_misses_without_fabricating_empty_hours() {
    let source = BYBIT_SPOT;
    let mut cache = DailyArchives::default();
    let text = format!("{SPOT_HEADER}1,1793491200240,0.2,10,buy,0\n");
    let hours = parse(&text, source, UTC_DAY, 1.0).unwrap();
    cache.days.insert(
        (source, UTC_DAY),
        Day {
            checked_at: Utc::now().timestamp_millis() as u64,
            instrument: Instrument::Ethena,
            unit: 1.0,
            hours,
        },
    );
    let client = reqwest::Client::new();
    for _ in 0..2 {
        assert_eq!(
            cache
                .load(&client, source, UTC_DAY, 1.0, Instrument::Ethena, None)
                .await
                .unwrap()
                .observations,
            1
        );
        assert!(cache
            .load(
                &client,
                source,
                UTC_DAY + HOUR,
                1.0,
                Instrument::Ethena,
                None
            )
            .await
            .is_none());
    }
    cache
        .days
        .get_mut(&(source, UTC_DAY))
        .unwrap()
        .hours
        .clear();
    assert!(cache
        .load(&client, source, UTC_DAY, 1.0, Instrument::Ethena, None)
        .await
        .is_none());
}

#[test]
fn provider_provenance_round_trips_and_old_caches_remain_readable() {
    let text = format!("{SPOT_HEADER}1,1793491200240,0.2,10,buy,0\n");
    let hours = parse(&text, BYBIT_SPOT, UTC_DAY, 1.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = cache_path(dir.path(), UTC_DAY, BYBIT_SPOT);
    save_cache(&path, &hours[&UTC_DAY]).unwrap();
    assert_eq!(
        cache::read_cache(&path, UTC_DAY, BYBIT_SPOT, 1.0)
            .unwrap()
            .provider,
        Provider::BybitArchive
    );
    let mut old = serde_json::to_value(&hours[&UTC_DAY]).unwrap();
    old["version"] = serde_json::json!(4);
    old.as_object_mut().unwrap().remove("provider");
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    assert_eq!(
        cache::read_cache(&path, UTC_DAY, BYBIT_SPOT, 1.0)
            .unwrap()
            .provider,
        Provider::Legacy
    );
}

#[tokio::test]
async fn official_precedence_and_missing_hour_fallback_do_not_add_overlapping_sources() {
    use std::sync::atomic::AtomicUsize;
    let requests = Arc::new(AtomicUsize::new(0));
    let observed = requests.clone();
    let app = axum::Router::new().route(
        "/fallback",
        axum::routing::get(move || {
            observed.fetch_add(1, Ordering::SeqCst);
            async { axum::http::StatusCode::NOT_FOUND }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/fallback", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut config = crate::config::Config::default().binance;
    config.symbol = "ENAUSDT".into();
    let mut daily = DailyArchives::default();
    let text = format!("{SPOT_HEADER}1,1793491200240,0.2,10,buy,0\n");
    daily.days.insert(
        (BYBIT_SPOT, UTC_DAY),
        Day {
            checked_at: Utc::now().timestamp_millis() as u64,
            instrument: Instrument::Ethena,
            unit: 1.0,
            hours: parse(&text, BYBIT_SPOT, UTC_DAY, 1.0).unwrap(),
        },
    );
    let mut provider = providers::Downloader::with_endpoint(daily, endpoint);
    let mut files = BTreeMap::new();
    for _ in 0..2 {
        let summary = provider
            .download(&client, BYBIT_SPOT, UTC_DAY, 1.0, &config, None)
            .await
            .unwrap()
            .unwrap();
        files.insert((UTC_DAY, BYBIT_SPOT), summary);
    }
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    assert_eq!(files.len(), 1);
    assert_eq!(files[&(UTC_DAY, BYBIT_SPOT)].observations, 1);
    assert!(provider
        .download(&client, BYBIT_SPOT, UTC_DAY + HOUR, 1.0, &config, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    // The worker can still try official days after the fallback failure budget is exhausted.
    let mut failures = SourceFailures::new(sources().len());
    for _ in 0..8 {
        failures.record(BYBIT_SPOT, false);
    }
    assert!(!failures.can_attempt(BYBIT_SPOT));
    assert!(sources()[BYBIT_SPOT].has_official_trades());
    assert!(provider
        .preferred(&client, BYBIT_SPOT, UTC_DAY, 1.0, &config, None)
        .await
        .is_some());
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn official_requests_wait_for_selected_chart() {
    use std::sync::atomic::AtomicUsize;
    let requests = Arc::new(AtomicUsize::new(0));
    let observed = requests.clone();
    let app = axum::Router::new().route(
        "/day",
        axum::routing::get(move || {
            observed.fetch_add(1, Ordering::SeqCst);
            async { "data" }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url: reqwest::Url = format!("http://{}/day", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let scheduler = HistoryScheduler::new();
    let pass = scheduler.begin(Instrument::Ethena);
    assert!(tokio::time::timeout(
        Duration::from_millis(50),
        get(&client, url.clone(), 1, 10, Some(&pass))
    )
    .await
    .is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    let chart = scheduler.select(Instrument::Ethena);
    assert_eq!(
        get(&client, url.clone(), 1, 10, Some(&pass))
            .await
            .unwrap()
            .unwrap(),
        b"data"
    );
    drop(chart);
    assert!(tokio::time::timeout(
        Duration::from_millis(50),
        get(&client, url, 1, 10, Some(&pass))
    )
    .await
    .is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    server.abort();
}

/// Downloads one official day per feed, compares one event hour against the independent
/// collector, and fails on material volume/delta/count differences. Run for each supported
/// symbol with BACKFILL_SMOKE_SYMBOL and BACKFILL_SMOKE_HOUR_MS to make a probe reproducible.
#[tokio::test]
#[ignore = "downloads public daily archives and third-party comparison data"]
async fn live_official_overlap() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .try_init();
    let hour = std::env::var("BACKFILL_SMOKE_HOUR_MS")
        .ok()
        .map(|s| s.parse::<u64>().unwrap())
        .unwrap_or_else(|| (Utc::now().timestamp_millis() as u64 / DAY - 3) * DAY + 12 * HOUR);
    let instrument = std::env::var("BACKFILL_SMOKE_SYMBOL")
        .ok()
        .and_then(|s| Instrument::from_symbol(&s))
        .unwrap_or(Instrument::Bitcoin);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap();
    let unit = contract_size(instrument, &client).await.unwrap();
    let mut config = crate::config::Config::default().binance;
    config.symbol = instrument.symbol().into();
    let mut cache = DailyArchives::default();
    for source in [BYBIT_PERP, BYBIT_SPOT, OKX_PERP, OKX_SPOT] {
        let spec = sources()[source];
        let official = cache
            .load(&client, source, hour, spec.unit(unit), instrument, None)
            .await
            .unwrap_or_else(|| panic!("missing/rejected official {} at {hour}", spec.exchange()));
        let fallback = providers::download(&client, source, hour, spec.unit(unit), &config)
            .await
            .unwrap()
            .unwrap();
        let mut mismatch_minutes = 0;
        let mut official_volume = 0.0;
        let mut fallback_volume = 0.0;
        for time in (hour..hour + HOUR).step_by(MINUTE as usize) {
            let a = official.minutes.get(&time).cloned().unwrap_or_default();
            let b = fallback.minutes.get(&time).cloned().unwrap_or_default();
            official_volume += a.volume;
            fallback_volume += b.volume;
            let tolerance = (a.volume * 0.01).max(0.01);
            if (a.volume - b.volume).abs() > tolerance
                || (a.delta - b.delta).abs() > tolerance
                || a.trade_count
                    .unwrap_or(0)
                    .abs_diff(b.trade_count.unwrap_or(0)) as f64
                    > (a.trade_count.unwrap_or(0) as f64 * 0.01).max(1.0)
            {
                mismatch_minutes += 1;
            }
        }
        eprintln!("{} {} hour={hour}: official_count={} fallback_count={} official_volume={official_volume} fallback_volume={fallback_volume} differing_minutes={mismatch_minutes}",
            instrument.symbol(), spec.exchange(), official.observations, fallback.observations);
        assert!(
            mismatch_minutes <= 3,
            "material overlap mismatch for {}",
            spec.exchange()
        );
        assert!((official_volume - fallback_volume).abs() <= (official_volume * 0.01).max(0.01));
    }
}
