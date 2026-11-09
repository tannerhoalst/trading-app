use super::*;
use crate::domain::{Candle, DataProvenance};

const TIME: u64 = 1_790_812_800_000; // 2026-10-01 00:00 UTC

#[test]
fn v2_caches_reuse_required_inputs() {
    let dir = tempfile::tempdir().unwrap();
    for ((hour, source), mut summary) in complete_files() {
        summary.version = 2;
        let path = cache_path(dir.path(), hour, source);
        save_cache(&path, &summary).unwrap();
        assert_eq!(
            read_cache(&path, hour, source, summary.unit).is_some(),
            sources()[source].kind != Kind::Retired
        );
    }
}

fn trade(id: i64, time: u64, price: &str, maker: bool) -> Row {
    Row::new(vec![
        ("symbol".into(), Field::Str("BTCUSDT".into())),
        (
            "received_time".into(),
            Field::Long(((TIME + 100) * 1_000_000) as i64),
        ),
        ("trade_time".into(), Field::Long(time as i64)),
        ("trade_id".into(), Field::Long(id)),
        ("price".into(), Field::Str(price.into())),
        ("quantity".into(), Field::Str("2".into())),
        ("is_buyer_maker".into(), Field::Bool(maker)),
    ])
}
fn parse(rows: Vec<Row>) -> Result<FileSummary> {
    summarize(Instrument::Bitcoin, rows.into_iter().map(Ok), 0, TIME, 1.0)
}
fn row(time: u64) -> TotalData {
    TotalData {
        candle_checked_at_ms: 0,
        revisions: Default::default(),
        candle_open_time_secs: time / 1_000,
        current_time_ms: time + MINUTE - 1,
        candle: Candle {
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            volume: 200.0,
        },
        open_interest: 0.0,
        open_interest_ohlc: None,
        trade_delta: None,
        cumulative_perp_volume_delta: 0.0,
        cumulative_spot_volume_delta: 0.0,
        funding: Default::default(),
        provenance: DataProvenance {
            candle: MetricSource::FuturesKline,
            ..Default::default()
        },
    }
}

#[test]
fn failed_funding_does_not_stop_older_trade_backfill() {
    let sources = sources();
    let mut failures = SourceFailures::new(sources.len());
    let mut attempts = vec![0; sources.len()];
    for _hour in 0..24 {
        for (index, source) in sources.iter().enumerate() {
            if failures.can_attempt(index) {
                attempts[index] += 1;
                failures.record(index, source.kind != Kind::Funding);
            }
        }
    }
    for (index, source) in sources.iter().enumerate() {
        assert_eq!(
            attempts[index],
            if source.kind == Kind::Funding { 8 } else { 24 }
        );
    }
    // A new pass retries paused feeds; isolated failures do not accumulate
    // across successful downloads from the same feed.
    let mut next_pass = SourceFailures::new(sources.len());
    for _ in 0..24 {
        assert!(next_pass.can_attempt(0));
        next_pass.record(0, false);
        next_pass.record(0, true);
    }
    assert!(next_pass.can_attempt(0));
}

#[test]
fn deduplicates_replays_and_rejects_conflicting_ids_and_invalid_values() {
    let sample = trade(1, TIME, "100", false);
    let summary = parse(vec![
        sample.clone(),
        sample,
        trade(2, TIME + 1, "100", true),
        trade(3, TIME - 1, "100", false),
    ])
    .unwrap();
    assert_eq!(summary.observations, 2);
    assert_eq!(summary.minutes[&TIME].trade_count, Some(2));
    assert_eq!(summary.minutes[&TIME].volume, 400.0);
    assert_eq!(summary.minutes[&TIME].delta, 0.0);
    assert!(parse(vec![
        trade(1, TIME, "100", false),
        trade(1, TIME, "101", false)
    ])
    .is_err());
    for value in ["NaN", "inf", "-1", "0", "1e300"] {
        assert!(parse(vec![trade(1, TIME, value, false)]).is_err());
    }
    assert!(parse(vec![trade(1, TIME + HOUR, "100", false)]).is_err());
}

#[test]
fn timestamp_units_and_okx_contract_conversion() {
    let mut columns = trade(1, TIME, "100", false).into_columns();
    columns[0].1 = Field::Str("BTC-USDT-SWAP".into());
    let index = sources()
        .iter()
        .position(|s| s.venue == 2 && !s.spot && s.kind == Kind::Trades)
        .unwrap();
    let summary = summarize(
        Instrument::Bitcoin,
        vec![Ok(Row::new(columns))].into_iter(),
        index,
        TIME,
        0.01,
    )
    .unwrap();
    assert_eq!(summary.minutes[&TIME].delta, 2.0);
    let sample = Row::new(vec![
        ("ns".into(), Field::Long((TIME * 1_000_000) as i64)),
        ("ms".into(), Field::Long(TIME as i64)),
        ("seconds".into(), Field::Long((TIME / 1_000) as i64)),
    ]);
    assert_eq!(timestamp(&sample, "ns"), Some(TIME));
    assert_eq!(timestamp(&sample, "ms"), Some(TIME));
    assert_eq!(timestamp(&sample, "seconds"), None);
}

fn complete_files() -> BTreeMap<(u64, usize), FileSummary> {
    sources()
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let mut file = FileSummary {
                provider: Provider::Legacy,
                validation: Default::default(),
                version: CACHE_VERSION,
                hour: TIME,
                source: index,
                unit: 1.0,
                minutes: BTreeMap::new(),
                observations: 1,
            };
            let mut minute = Minute::default();
            match spec.kind {
                Kind::Trades => {
                    minute.trade_count = Some(3);
                    minute.delta = if spec.spot { -200.0 } else { 200.0 };
                    minute.volume = 200.0;
                    minute.price = Some(Timed {
                        time: TIME + 59_000,
                        value: 100.0,
                    });
                }
                Kind::Oi => archive::remember_oi(
                    &mut minute,
                    Timed {
                        time: TIME + 59_000,
                        value: 10.0,
                    },
                ),
                Kind::Funding => {
                    minute.funding = Some(Funding {
                        time: TIME,
                        rate: 0.0001,
                        next: TIME + HOUR,
                    })
                }
                Kind::Retired => {}
            }
            file.minutes.insert(TIME, minute);
            ((TIME, index), file)
        })
        .collect()
}

#[test]
fn gaps_are_not_zero_future_samples_are_not_used_and_volume_mismatch_is_rejected() {
    let mut files = complete_files();
    let evaluate = |files: &BTreeMap<_, _>| {
        reconstruct(&[row(TIME)], files, TIME, TIME + HOUR)
            .0
            .remove(0)
    };
    let full = evaluate(&files);
    assert_eq!(full.trade_delta.unwrap().perp, 800.0);
    assert_eq!(full.trade_delta.unwrap().spot, -800.0);
    assert_eq!(full.trade_delta.unwrap().perp_volume, Some(800.0));
    assert_eq!(full.trade_delta.unwrap().spot_volume, Some(800.0));
    assert_eq!(full.open_interest, 40.0);
    assert_eq!(full.funding.funding_venues, 8); // Unknown funding intervals are not guessed.
    files.remove(&(TIME, 1));
    assert!(evaluate(&files).trade_delta.is_none());
    files = complete_files();
    files
        .get_mut(&(TIME, 0))
        .unwrap()
        .minutes
        .get_mut(&TIME)
        .unwrap()
        .volume = 2_000.0;
    assert!(evaluate(&files).trade_delta.is_none());
    files = complete_files();
    let oi_source = sources().iter().position(|s| s.kind == Kind::Oi).unwrap();
    files
        .get_mut(&(TIME, oi_source))
        .unwrap()
        .minutes
        .get_mut(&TIME)
        .unwrap()
        .oi
        .as_mut()
        .unwrap()
        .time += MINUTE;
    assert!(evaluate(&files).open_interest_ohlc.is_none());
}

#[test]
fn backfill_cache_keeps_the_second_week_and_expires_older_hours() {
    let dir = tempfile::tempdir().unwrap();
    let summary = parse(vec![trade(1, TIME, "100", false)]).unwrap();
    let retained_path = cache_path(dir.path(), TIME, 0);
    save_cache(&retained_path, &summary).unwrap();
    let mut old = summary;
    old.hour -= 2 * 24 * HOUR;
    let expired_path = cache_path(dir.path(), old.hour, 0);
    save_cache(&expired_path, &old).unwrap();

    let now = TIME + 13 * 24 * HOUR;
    let files = cache::read_available(
        dir.path(),
        now - BACKFILL_WINDOW,
        now,
        0.01,
        &BTreeSet::new(),
    );
    assert!(files.contains_key(&(TIME, 0)));
    assert!(retained_path.exists());
    assert!(!expired_path.exists());
}

#[test]
fn cache_round_trip_and_repeated_merge_protect_reconciled_observations() {
    let dir = tempfile::tempdir().unwrap();
    let summary = parse(vec![trade(1, TIME, "100", false)]).unwrap();
    let path = cache_path(dir.path(), TIME, 0);
    save_cache(&path, &summary).unwrap();
    assert!(read_cache(&path, TIME, 0, 1.0).is_some());
    assert!(read_cache(&path, TIME, 0, 0.01).is_none());
    let source = sources()
        .iter()
        .position(|s| s.venue == 2 && s.kind == Kind::Oi)
        .unwrap();
    let mut oi_summary = complete_files().remove(&(TIME, source)).unwrap();
    oi_summary.unit = 0.01;
    save_cache(&cache_path(dir.path(), TIME, source), &oi_summary).unwrap();
    assert_eq!(cached_contract_size(dir.path(), TIME + HOUR), Some(0.01));
    assert_eq!(
        cached_contract_size(dir.path(), TIME + 13 * 24 * HOUR),
        Some(0.01)
    );
    assert_eq!(
        cached_contract_size(dir.path(), TIME + BACKFILL_WINDOW + 2 * HOUR),
        None
    );
    let historical = reconstruct(&[row(TIME)], &complete_files(), TIME, TIME + HOUR).0;
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.push(row(TIME));
    buffer.merge_archive(historical.clone());
    buffer.merge_archive(historical.clone());
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 800.0);
    let mut live = row(TIME);
    live.provenance.candle = MetricSource::LiveStream;
    live.provenance.perp_cvd = MetricSource::LiveStream;
    live.provenance.spot_cvd = MetricSource::LiveStream;
    live.trade_delta = Some(TradeDelta {
        coverage_mask: 0,
        finalized: false,
        perp: 123.0,
        spot: 456.0,
        trade_count: None,
        perp_volume: Some(500.0),
        spot_volume: Some(500.0),
        complete: true,
    });
    live.funding.funding_rate = Some(0.0);
    buffer.push(live);
    buffer.merge_archive(historical);
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 800.0);
    assert_eq!(
        buffer.get_all_data()[0].trade_delta.unwrap().trade_count,
        Some(24)
    );
    assert_eq!(buffer.get_all_data()[0].funding.funding_rate, Some(0.0));
}

#[test]
fn old_caches_refresh_only_sources_with_new_fields() {
    let dir = tempfile::tempdir().unwrap();
    for ((hour, source), mut summary) in complete_files() {
        summary.version = 1;
        let path = cache_path(dir.path(), hour, source);
        save_cache(&path, &summary).unwrap();
        assert_eq!(
            read_cache(&path, hour, source, 1.0).is_some(),
            sources()[source].kind != Kind::Trades && sources()[source].kind != Kind::Retired
        );
    }
}

#[test]
fn tape_backfill_requires_all_feeds_and_replaces_incomplete_live_counts() {
    let mut files = complete_files();
    let evaluate = |files: &BTreeMap<_, _>| {
        reconstruct(&[row(TIME)], files, TIME, TIME + HOUR)
            .0
            .remove(0)
    };
    let archived = evaluate(&files);
    assert_eq!(archived.trade_delta.unwrap().trade_count, Some(24));
    files.remove(&(TIME, 0));
    assert!(evaluate(&files).trade_delta.is_none());
    let mut live = row(TIME);
    live.provenance.perp_cvd = MetricSource::PersistedLive;
    live.provenance.spot_cvd = MetricSource::PersistedLive;
    live.trade_delta = Some(TradeDelta {
        coverage_mask: 0,
        finalized: false,
        trade_count: Some(7),
        perp_volume: Some(10.0),
        spot_volume: Some(10.0),
        ..Default::default()
    });
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.push(live);
    buffer.merge_archive(vec![archived.clone()]);
    buffer.merge_archive(vec![archived]);
    assert_eq!(
        buffer.get_all_data()[0].trade_delta.unwrap().trade_count,
        Some(24)
    );
}

#[test]
fn flow_volume_upgrade_replaces_legacy_ratios_atomically_and_preserves_new_live_observations() {
    let archive = reconstruct(&[row(TIME)], &complete_files(), TIME, TIME + HOUR)
        .0
        .remove(0);
    let mut legacy = row(TIME);
    legacy.provenance.perp_cvd = MetricSource::PersistedLive;
    legacy.provenance.spot_cvd = MetricSource::PersistedLive;
    legacy.trade_delta = Some(TradeDelta {
        coverage_mask: 255,
        finalized: true,
        perp: 123.0,
        spot: -45.0,
        trade_count: Some(7),
        complete: true,
        ..Default::default()
    });
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.push(legacy.clone());
    buffer.merge_archive(vec![archive.clone()]);
    let upgraded = buffer.get_all_data()[0].trade_delta.unwrap();
    assert_eq!(upgraded.perp, 800.0);
    assert_eq!(upgraded.spot, -800.0);
    assert_eq!(upgraded.perp_volume, Some(800.0));
    assert_eq!(upgraded.spot_volume, Some(800.0));
    assert!(!upgraded.complete);
    legacy.trade_delta.as_mut().unwrap().perp_volume = Some(200.0);
    legacy.trade_delta.as_mut().unwrap().spot_volume = Some(100.0);
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.push(legacy);
    buffer.merge_archive(vec![archive]);
    let live = buffer.get_all_data()[0].trade_delta.unwrap();
    assert_eq!(live.perp, 123.0);
    assert_eq!(live.perp_volume, Some(200.0));
    assert_eq!(live.spot_volume, Some(100.0));
    assert_eq!(live.trade_count, Some(7));
}

#[test]
fn legacy_hours_without_tape_counts_are_not_skipped_by_backfill() {
    let mut rows: Vec<_> = (0..60)
        .map(|minute| {
            let mut saved = row(TIME + minute * MINUTE);
            saved.provenance.candle = MetricSource::PersistedLive;
            saved.provenance.open_interest = MetricSource::PersistedLive;
            saved.trade_delta = Some(TradeDelta {
                coverage_mask: 0,
                finalized: false,
                complete: true,
                trade_count: None,
                ..Default::default()
            });
            saved.funding.funding_rate = Some(0.0);
            saved.funding.funding_rate = Some(0.0);
            saved
        })
        .collect();
    // These rows predate tape speed. CVD completeness alone must not skip the spot archives.
    assert_ne!(complete_local_hours(&rows).get(&TIME), Some(&60));
    for row in &mut rows {
        row.trade_delta.as_mut().unwrap().trade_count = Some(0);
    }
    // Legacy denominators must be backfilled before an hour can be skipped.
    assert_ne!(complete_local_hours(&rows).get(&TIME), Some(&60));
    for row in &mut rows {
        let delta = row.trade_delta.as_mut().unwrap();
        delta.perp_volume = Some(0.0);
        delta.spot_volume = Some(0.0);
        delta.coverage_mask = 255;
        delta.finalized = true;
    }
    // An observed zero is valid. Complete new-format hours retain the optimization.
    assert_eq!(complete_local_hours(&rows).get(&TIME), Some(&60));
    rows[59].trade_delta.as_mut().unwrap().trade_count = None;
    assert_ne!(complete_local_hours(&rows).get(&TIME), Some(&60));
}

#[test]
fn archived_deltas_fill_legacy_persisted_cvd_without_overwriting_live_prices() {
    // Older versions saved weekly cumulative CVD with live provenance, but no
    // candle deltas. Reproduce an actual persisted-row restore before backfill.
    let dir = tempfile::tempdir().unwrap();
    let path = crate::storage::minutes::minute_rows_path(dir.path(), TIME);
    let mut legacy = row(TIME);
    legacy.provenance.candle = MetricSource::LiveStream;
    legacy.provenance.perp_cvd = MetricSource::LiveStream;
    legacy.provenance.spot_cvd = MetricSource::LiveStream;
    legacy.cumulative_perp_volume_delta = 12345.0;
    legacy.cumulative_spot_volume_delta = 6789.0;
    legacy.funding.funding_rate = Some(0.0);
    crate::storage::minutes::append(&path, TIME, TIME + MINUTE, &legacy).unwrap();
    let restored = crate::storage::minutes::load(&path, TIME).unwrap();
    assert_eq!(restored[0].provenance.perp_cvd, MetricSource::PersistedLive);
    assert!(restored[0].trade_delta.is_none());

    let historical = reconstruct(&restored, &complete_files(), TIME, TIME + HOUR).0;
    assert_eq!(historical[0].trade_delta.unwrap().perp, 800.0);
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.replace_all(restored);
    buffer.merge_archive(historical.clone());
    buffer.merge_archive(historical);
    let merged = buffer.get_all_data().remove(0);
    assert_eq!(merged.trade_delta.unwrap().perp, 800.0);
    assert_eq!(merged.trade_delta.unwrap().spot, -800.0);
    assert_eq!(merged.provenance.perp_cvd, MetricSource::HistoricalArchive);
    assert_eq!(merged.provenance.spot_cvd, MetricSource::HistoricalArchive);
    assert_eq!(merged.provenance.candle, MetricSource::PersistedLive);
    assert_eq!(merged.candle.close, legacy.candle.close);
    assert_eq!(merged.cumulative_perp_volume_delta, 12345.0);
    assert_eq!(merged.funding.funding_rate, Some(0.0));

    // A later unavailable archive response must not erase already restored deltas.
    buffer.merge_archive(vec![row(TIME)]);
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 800.0);
}

#[test]
fn historical_profile_is_idempotent_and_does_not_bridge_gaps() {
    use crate::indicators::{candles::IndicatorConfig, open_interest_profile::OpenInterestProfile};
    let settings = IndicatorConfig {
        ..Default::default()
    };
    let moments = [
        HistoricalMoment {
            time: TIME,
            weight: 10.0,
            weighted_price: 1_000.0,
        },
        HistoricalMoment {
            time: TIME + MINUTE,
            weight: 20.0,
            weighted_price: 2_000.0,
        },
    ];
    let mut profile = OpenInterestProfile::new(50.0, 70.0, settings.weekly_session_start_utc);
    profile.observe(100.0, 100.0, TIME + 5 * MINUTE);
    profile.observe(100.0, 110.0, TIME + 6 * MINUTE);
    profile.replace_historical_minutes(&moments, TIME + 6 * MINUTE);
    profile.replace_historical_minutes(&moments, TIME + 6 * MINUTE);
    assert_eq!(profile.snapshot().net_open_interest_change, 20.0);
    let gapped = [
        moments[0],
        HistoricalMoment {
            time: TIME + 3 * MINUTE,
            ..moments[1]
        },
    ];
    profile.replace_historical_minutes(&gapped, TIME + 6 * MINUTE);
    assert_eq!(profile.snapshot().net_open_interest_change, 10.0);
}

#[test]
fn funding_normalizes_only_observed_settlement_transitions_and_oi_expires() {
    let mut files = complete_files();
    let later_time = TIME + 8 * HOUR;
    let mut later = BTreeMap::new();
    for (index, spec) in sources().iter().enumerate() {
        let mut file = files[&(TIME, index)].clone();
        file.hour = later_time;
        let mut sample = file.minutes.remove(&TIME).unwrap();
        if let Some(price) = &mut sample.price {
            price.time += 8 * HOUR;
        }
        if let Some(oi) = &mut sample.oi {
            oi.time += 8 * HOUR;
        }
        if let Some(funding) = &mut sample.funding {
            funding.time = later_time;
            funding.next = later_time + 8 * HOUR;
            let old = files
                .get_mut(&(TIME, index))
                .unwrap()
                .minutes
                .get_mut(&TIME)
                .unwrap()
                .funding
                .as_mut()
                .unwrap();
            old.next = later_time;
            old.time = later_time - MINUTE;
        }
        file.minutes.insert(later_time, sample);
        later.insert((later_time, index), file);
        assert!(spec.venue < 4);
    }
    files.extend(later);
    let rows = [row(later_time), row(later_time + 6 * MINUTE)];
    let (history, _) = reconstruct(&rows, &files, later_time, later_time + HOUR);
    assert_eq!(history[0].funding.funding_venues, 15);
    assert!((history[0].funding.funding_rate.unwrap() - 0.000275).abs() < 1e-12);
    assert!(history[1].open_interest_ohlc.is_none());
    assert!(history[1].funding.funding_rate.is_none());
}

#[test]
fn ethena_archives_validate_the_correct_symbol_and_large_base_unit_oi() {
    let mut ena_trade = trade(1, TIME, "0.18735", false);
    let mut fields: Vec<_> = ena_trade
        .get_column_iter()
        .map(|(name, field)| (name.clone(), field.clone()))
        .collect();
    fields[0].1 = Field::Str("ENAUSDT".into());
    ena_trade = Row::new(fields);
    let summary = summarize(
        Instrument::Ethena,
        vec![Ok(ena_trade.clone())].into_iter(),
        0,
        TIME,
        1.0,
    )
    .unwrap();
    assert!((summary.minutes[&TIME].volume - 0.37470).abs() < 1e-12);
    assert!(summarize(
        Instrument::Bitcoin,
        vec![Ok(ena_trade)].into_iter(),
        0,
        TIME,
        1.0
    )
    .is_err());
    let source = sources()
        .iter()
        .position(|s| s.venue == 2 && s.kind == Kind::Oi)
        .unwrap();
    let oi = Row::new(vec![
        ("symbol".into(), Field::Str("ENA-USDT-SWAP".into())),
        (
            "received_time".into(),
            Field::Long((TIME * 1_000_000) as i64),
        ),
        ("timestamp".into(), Field::Long(TIME as i64)),
        ("sum_open_interest".into(), Field::Double(20_000_000.0)),
    ]);
    let summary = summarize(
        Instrument::Ethena,
        vec![Ok(oi)].into_iter(),
        source,
        TIME,
        10.0,
    )
    .unwrap();
    assert_eq!(summary.minutes[&TIME].oi.unwrap().value, 200_000_000.0);
}

/// Opt-in integration probe: downloads one real hour from every supported archive feed,
/// validates Binance's archived volume against its official klines, and reconstructs indicators.
#[tokio::test]
#[ignore = "downloads public historical data; requires network access"]
async fn live_archive_smoke() {
    let hour = std::env::var("BACKFILL_SMOKE_HOUR_MS")
        .ok()
        .map(|value| value.parse::<u64>().unwrap())
        .unwrap_or_else(|| (Utc::now().timestamp_millis() as u64 / (24 * HOUR) - 2) * 24 * HOUR);
    assert_eq!(hour % HOUR, 0);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let instrument = std::env::var("BACKFILL_SMOKE_SYMBOL")
        .ok()
        .and_then(|s| Instrument::from_symbol(&s))
        .unwrap_or(Instrument::Bitcoin);
    let mut config = crate::config::Config::default().binance;
    config.symbol = instrument.symbol().into();
    let unit = contract_size(instrument, &client).await.unwrap();
    let mut files = BTreeMap::new();
    for (index, source) in sources().iter().enumerate() {
        let file = download(&client, index, hour, source.unit(unit), &config).await;
        eprintln!(
            "{} {}: {:?}",
            source.exchange(),
            source.name(),
            file.as_ref().map(|f| f.as_ref().map(|f| f.observations))
        );
        match file.unwrap() {
            Some(file) => {
                files.insert((hour, index), file);
            }
            None if source.kind == Kind::Retired => {}
            None => panic!(
                "smoke hour is missing {} {}",
                source.exchange(),
                source.name()
            ),
        }
    }
    let candles: Vec<Vec<serde_json::Value>> = client
        .get("https://fapi.binance.com/fapi/v1/klines")
        .query(&[
            ("symbol", instrument.symbol().to_owned()),
            ("interval", "1m".to_owned()),
            ("startTime", hour.to_string()),
            ("endTime", (hour + HOUR - 1).to_string()),
            ("limit", "60".to_owned()),
        ])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let rows: Vec<_> = candles
        .iter()
        .map(|c| {
            let mut r = row(c[0].as_u64().unwrap());
            let n = |i: usize| c[i].as_str().unwrap().parse::<f64>().unwrap();
            r.candle = Candle {
                open: n(1),
                high: n(2),
                low: n(3),
                close: n(4),
                volume: n(7),
            };
            r
        })
        .collect();
    let (history, moments) = reconstruct(&rows, &files, hour, hour + HOUR);
    let cvd = history.iter().filter(|r| r.trade_delta.is_some()).count();
    let oi = history
        .iter()
        .filter(|r| r.open_interest_ohlc.is_some())
        .count();
    let funding = history
        .iter()
        .filter(|r| r.funding.funding_rate.is_some())
        .count();
    eprintln!(
        "minutes: CVD={cvd}, OI={oi}, funding={funding}, profile moments={}",
        moments.len()
    );
    // ENA's spot feeds can trade sparsely: absent observations must remain gaps.
    let minimum_cvd = if instrument == Instrument::Bitcoin {
        55
    } else {
        1
    };
    assert!(
        cvd >= minimum_cvd,
        "CVD validation rejected too many real minutes"
    );
    assert!(oi >= 45, "insufficient OI coverage");
    assert!(funding >= 45);
    assert!(moments.len() >= 40);
}

#[test]
fn cvd_archive_range_covers_hidden_5m_warmup_without_expanding_other_sources() {
    assert_eq!(PRICE_HISTORY_MINUTES, 19 * 24 * 60 + 5);
    for minute in 0..60 {
        let now = TIME + 30 * 24 * HOUR + minute * MINUTE;
        let first_visible = (now - (14 * 24 * 60 - 1) * MINUTE) / (5 * MINUTE) * (5 * MINUTE);
        let needed = first_visible - 1_439 * 5 * MINUTE;
        for spec in sources() {
            let start = source_start(now, spec.kind);
            assert_eq!(start % HOUR, 0);
            if spec.kind == Kind::Trades {
                assert!(start <= needed);
                let expected_window = (19 * 24 * 60 + 5) * MINUTE;
                assert_eq!(start, (now - expected_window) / HOUR * HOUR);
                assert!(now - start < expected_window + HOUR);
            } else {
                assert_eq!(start, (now - BACKFILL_WINDOW) / HOUR * HOUR);
            }
        }
    }
}

#[test]
fn hidden_cvd_archives_survive_cache_reload_and_reconstruct_without_oi_or_funding() {
    let dir = tempfile::tempdir().unwrap();
    let now = TIME + 18 * 24 * HOUR;
    for ((hour, index), summary) in complete_files() {
        if sources()[index].kind == Kind::Trades {
            save_cache(&cache_path(dir.path(), hour, index), &summary).unwrap();
        }
    }
    let start = source_start(now, Kind::Trades);
    let files = cache::read_available(dir.path(), start, now, 1.0, &BTreeSet::new());
    assert_eq!(files.len(), 8);
    let (rows, _) = reconstruct(&[row(TIME)], &files, start, now);
    let delta = rows[0].trade_delta.unwrap();
    assert_eq!(delta.perp, 800.0);
    assert_eq!(delta.spot, -800.0);
    assert!(rows[0].funding.funding_rate.is_none());
    assert!(rows[0].open_interest_ohlc.is_none());
}

#[test]
fn active_archive_sources_preserve_cache_ids_and_exclude_retired_feeds() {
    let specs = sources();
    let active: Vec<_> = specs
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind != Kind::Retired)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(
        active,
        vec![0, 1, 2, 3, 5, 6, 7, 8, 10, 11, 12, 13, 15, 16, 17, 18]
    );
    assert_eq!(specs[12].venue, 2);
    assert_eq!(specs[12].kind, Kind::Oi);
}

fn dense_fixture(hours: u64) -> (Vec<TotalData>, BTreeMap<(u64, usize), FileSummary>) {
    let templates = complete_files();
    let mut files = BTreeMap::new();
    for hour in 0..hours {
        for (&(_, source), template) in &templates {
            if sources()[source].kind == Kind::Retired {
                continue;
            }
            let mut file = template.clone();
            file.hour = TIME + hour * HOUR;
            file.minutes.clear();
            for minute in 0..60 {
                let time = file.hour + minute * MINUTE;
                let mut sample = template.minutes[&TIME].clone();
                if let Some(price) = &mut sample.price {
                    price.time = time + 59_000;
                }
                if let Some(oi) = &mut sample.oi {
                    oi.time = time + 59_000;
                    oi.value += (hour * 60 + minute) as f64;
                }
                if let Some(funding) = &mut sample.funding {
                    funding.time = time;
                    funding.next = file.hour + HOUR;
                }
                file.minutes.insert(time, sample);
            }
            files.insert((file.hour, source), file);
        }
    }
    (
        (0..hours * 60)
            .map(|minute| row(TIME + minute * MINUTE))
            .collect(),
        files,
    )
}

#[tokio::test]
async fn batched_history_matches_full_reconstruction_and_publishes_only_changes() {
    let directory = tempfile::tempdir().unwrap();
    let ctx = crate::app::test_market(directory.path());
    let (rows, mut files) = dense_fixture(6);
    ctx.state.buffer.lock().await.replace_all(rows.clone());
    let mut receiver = ctx.publisher.live_tx.subscribe();
    let mut publication = Publication::new();
    let range = TIME..TIME + 6 * HOUR;
    publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(range.end + MINUTE),
        )
        .await;
    while receiver.try_recv().is_ok() {}
    let changed_hour = TIME + 2 * HOUR;
    let file = files.get_mut(&(changed_hour, 0)).unwrap();
    file.minutes.get_mut(&changed_hour).unwrap().delta = 150.0;
    // A missing OI sample at the boundary must still use the preceding hour's observation.
    files
        .get_mut(&(changed_hour, 2))
        .unwrap()
        .minutes
        .remove(&changed_hour);
    publication.changed(changed_hour);
    publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(range.end + MINUTE),
        )
        .await;
    let (mut full, moments) = reconstruct(&rows, &files, range.start, range.end);
    let actual_profile = ctx.state.open_interest_profile.lock().await.clone();
    let mut expected_profile = actual_profile.clone();
    expected_profile.replace_historical_minutes(&moments, range.end + MINUTE);
    assert!(expected_profile.snapshot().total_open_interest_activity > 0.0);
    assert_eq!(actual_profile.snapshot(), expected_profile.snapshot());
    let actual = ctx.state.buffer.lock().await.get_all_data();
    for (expected, observed) in full.iter_mut().zip(&actual) {
        expected.revisions = observed.revisions;
    }
    assert_eq!(
        actual.iter().map(ChartMinute::from).collect::<Vec<_>>(),
        full.iter().map(ChartMinute::from).collect::<Vec<_>>()
    );
    let mut published_rows = 0;
    while let Ok(message) = receiver.try_recv() {
        let value: serde_json::Value = serde_json::from_str(&message).unwrap();
        if value["type"] == "historical" {
            published_rows += value["data"].as_array().unwrap().len();
        }
    }
    assert!(
        published_rows > 0 && published_rows < 20,
        "only changed minutes should travel: {published_rows}"
    );
    // A repeat with identical data must not transmit another historical snapshot.
    publication.changed(changed_hour);
    publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(range.end + MINUTE),
        )
        .await;
    while let Ok(message) = receiver.try_recv() {
        let value: serde_json::Value = serde_json::from_str(&message).unwrap();
        assert_ne!(value["type"], "historical");
    }
    // Changing the inferred funding interval invalidates older observations too.
    files.retain(|(_, source), _| *source != 3);
    publication.changed(changed_hour);
    publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(range.end + MINUTE),
        )
        .await;
    let (mut full, moments) = reconstruct(&rows, &files, range.start, range.end);
    let actual_profile = ctx.state.open_interest_profile.lock().await.clone();
    let mut expected_profile = actual_profile.clone();
    expected_profile.replace_historical_minutes(&moments, range.end + MINUTE);
    assert!(expected_profile.snapshot().total_open_interest_activity > 0.0);
    assert_eq!(actual_profile.snapshot(), expected_profile.snapshot());
    let actual = ctx.state.buffer.lock().await.get_all_data();
    for (expected, observed) in full.iter_mut().zip(&actual) {
        expected.revisions = observed.revisions;
    }
    assert_eq!(
        actual.iter().map(ChartMinute::from).collect::<Vec<_>>(),
        full.iter().map(ChartMinute::from).collect::<Vec<_>>()
    );
}

#[test]
#[ignore = "manual reconstruction cost measurement"]
fn measure_history_reconstruction_cost() {
    let (rows, files) = dense_fixture(19 * 24);
    let start = std::time::Instant::now();
    let full = reconstruct(&rows, &files, TIME, TIME + 19 * 24 * HOUR).0;
    let full_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let changed = TIME + 10 * 24 * HOUR;
    let start = std::time::Instant::now();
    let partial = reconstruct(
        &rows,
        &files,
        changed - 11 * MINUTE,
        changed + HOUR + 11 * MINUTE,
    )
    .0;
    let partial_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let full_bytes = serde_json::to_vec(&HistoricalPayload::new(full))
        .unwrap()
        .len();
    let partial_bytes = serde_json::to_vec(&HistoricalPayload::new(partial.clone()))
        .unwrap()
        .len();
    eprintln!("full_rows={} range_rows={} full_ms={full_ms:.2} range_ms={partial_ms:.2} full_bytes={full_bytes} range_bytes={partial_bytes}", rows.len(), partial.len());
}
