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
#[test]
fn adjacent_receipt_files_recover_late_trades_once() {
    let h2 = TIME + HOUR;
    let late = |id, executed, received| {
        let row = trade(id, executed, "100", false);
        let mut fields: Vec<_> = row
            .get_column_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        fields[1].1 = Field::Long(received as i64);
        Ok(Row::new(fields))
    };
    let rows = [
        (TIME, late(1, h2 - 20, h2 - 10)),
        (h2, late(1, h2 - 20, h2 + 5)),
        (h2, late(2, h2 - 10, h2 + 10)),
        (h2, late(3, h2 + 1, h2 + 11)),
    ];
    let file =
        archive::summarize_received(Instrument::Bitcoin, rows.into_iter(), 0, TIME, 1.0).unwrap();
    assert_eq!(file.observations, 2);
    assert_eq!(file.minutes[&(h2 - MINUTE)].volume, 400.0);
}

#[test]
fn adjacent_oi_receipts_belong_to_their_observation_hour() {
    let next = TIME + HOUR;
    let oi = |time| {
        Ok(Row::new(vec![
            ("symbol".into(), Field::Str("BTCUSDT".into())),
            ("received_time".into(), Field::Long((next + MINUTE) as i64)),
            ("timestamp".into(), Field::Long(time as i64)),
            ("sum_open_interest".into(), Field::Double(100_000.0)),
        ]))
    };
    let rows = [(next, oi(next - 5 * MINUTE)), (next, oi(next))];
    let summary =
        archive::summarize_received(Instrument::Bitcoin, rows.into_iter(), 2, TIME, 1.0).unwrap();
    assert_eq!(summary.minutes.len(), 1);
    assert_eq!(
        summary.minutes[&(next - 5 * MINUTE)].oi.unwrap().time,
        next - 5 * MINUTE
    );
}

fn row(time: u64) -> TotalData {
    TotalData {
        oi_five_minute: None,
        perp_bands: None,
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
                provider: if spec.hyperliquid_perp() {
                    Provider::HyperliquidCheckedArchive
                } else {
                    Provider::Legacy
                },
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
    assert_eq!(full.trade_delta.unwrap().perp, 1000.0);
    assert_eq!(full.trade_delta.unwrap().spot, -1200.0);
    assert_eq!(full.trade_delta.unwrap().perp_volume, Some(1000.0));
    assert_eq!(full.trade_delta.unwrap().spot_volume, Some(1200.0));
    assert_eq!(full.open_interest, 50.0);
    assert_eq!(full.funding.funding_venues, 40); // Unknown funding intervals are not guessed.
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
    old.hour -= 8 * 24 * HOUR;
    let expired_path = cache_path(dir.path(), old.hour, 0);
    save_cache(&expired_path, &old).unwrap();

    let now = TIME + 13 * 24 * HOUR;
    let unknown = dir.path().join(format!("{}-notes.json", old.hour));
    std::fs::write(&unknown, "keep").unwrap();
    assert_eq!(cache::prune(dir.path(), now).unwrap(), 1);
    assert!(unknown.exists());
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
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 1000.0);
    let mut live = row(TIME);
    live.provenance.candle = MetricSource::LiveStream;
    live.provenance.perp_cvd = MetricSource::LiveStream;
    live.provenance.spot_cvd = MetricSource::LiveStream;
    live.trade_delta = Some(TradeDelta {
        universe_mask: crate::domain::Venue::TRADE_MASK,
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
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 1000.0);
    assert_eq!(
        buffer.get_all_data()[0].trade_delta.unwrap().trade_count,
        Some(33)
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
    assert_eq!(archived.trade_delta.unwrap().trade_count, Some(33));
    files.remove(&(TIME, 0));
    assert!(evaluate(&files).trade_delta.is_none());
    let mut live = row(TIME);
    live.provenance.perp_cvd = MetricSource::PersistedLive;
    live.provenance.spot_cvd = MetricSource::PersistedLive;
    live.trade_delta = Some(TradeDelta {
        universe_mask: crate::domain::Venue::TRADE_MASK,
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
        Some(33)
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
        universe_mask: crate::domain::Venue::TRADE_MASK,
        coverage_mask: crate::domain::Venue::TRADE_MASK,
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
    assert_eq!(upgraded.perp, 1000.0);
    assert_eq!(upgraded.spot, -1200.0);
    assert_eq!(upgraded.perp_volume, Some(1000.0));
    assert_eq!(upgraded.spot_volume, Some(1200.0));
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
                universe_mask: crate::domain::Venue::TRADE_MASK,
                coverage_mask: 0,
                finalized: false,
                complete: true,
                trade_count: None,
                ..Default::default()
            });
            saved.funding.funding_rate = Some(0.0);
            saved.funding.funding_venues = Venue::PERP_MASK;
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
        delta.coverage_mask = Venue::TRADE_MASK;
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
    assert_eq!(restored[0].provenance.perp_cvd, MetricSource::Unavailable);
    assert!(restored[0].trade_delta.is_none());

    let historical = reconstruct(&restored, &complete_files(), TIME, TIME + HOUR).0;
    assert_eq!(historical[0].trade_delta.unwrap().perp, 1000.0);
    let mut buffer = crate::storage::minute_buffer::MinuteHistory::new();
    buffer.replace_all(restored);
    buffer.merge_archive(historical.clone());
    buffer.merge_archive(historical);
    let merged = buffer.get_all_data().remove(0);
    assert_eq!(merged.trade_delta.unwrap().perp, 1000.0);
    assert_eq!(merged.trade_delta.unwrap().spot, -1200.0);
    assert_eq!(merged.provenance.perp_cvd, MetricSource::HistoricalArchive);
    assert_eq!(merged.provenance.spot_cvd, MetricSource::HistoricalArchive);
    assert_eq!(merged.provenance.candle, MetricSource::PersistedLive);
    assert_eq!(merged.candle.close, legacy.candle.close);
    assert_eq!(merged.cumulative_perp_volume_delta, 0.0);
    assert_eq!(merged.funding.funding_rate, Some(0.0));

    // A later unavailable archive response must not erase already restored deltas.
    buffer.merge_archive(vec![row(TIME)]);
    assert_eq!(buffer.get_all_data()[0].trade_delta.unwrap().perp, 1000.0);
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
        assert!(spec.venue < VENUES);
    }
    files.extend(later);
    let rows = [row(later_time), row(later_time + 6 * MINUTE)];
    let (history, _) = reconstruct(&rows, &files, later_time, later_time + HOUR);
    assert_eq!(history[0].funding.funding_venues, Venue::PERP_MASK);
    assert!((history[0].funding.funding_rate.unwrap() - 0.0019 / 5.0).abs() < 1e-12);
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
    let mut downloader = providers::Downloader::default();
    for (index, source) in sources().iter().enumerate() {
        if source.kind == Kind::Retired {
            continue;
        }
        let file = downloader
            .download(&client, index, hour, source.unit(unit), &config, None)
            .await;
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
    assert!(
        oi > 0,
        "no minutes had fresh OI from all five perpetual venues"
    );
    assert!(history
        .iter()
        .filter_map(|r| r.open_interest_ohlc)
        .all(|c| c.verified()));
    assert!(funding >= 45);
    for moment in moments {
        let row = history
            .iter()
            .find(|r| r.candle_open_time_secs * 1_000 == moment.time)
            .unwrap();
        assert_eq!(moment.weight, row.open_interest);
        assert!(moment.weighted_price.is_finite() && moment.weighted_price > 0.0);
    }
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
    assert_eq!(files.len(), 11);
    let (rows, _) = reconstruct(&[row(TIME)], &files, start, now);
    let delta = rows[0].trade_delta.unwrap();
    assert_eq!(delta.perp, 1000.0);
    assert_eq!(delta.spot, -1200.0);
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
        vec![0, 1, 2, 3, 5, 6, 7, 8, 10, 11, 12, 13, 15, 16, 17, 18, 20, 23, 24, 25, 26]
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
    publication.changed(changed_hour, sources()[0]);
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
    publication.changed(changed_hour, sources()[0]);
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
        assert_ne!(value["type"], "open_interest_profile");
    }
    // Changing the inferred funding interval invalidates older observations too.
    files.retain(|(_, source), _| *source != 3);
    publication.changed(changed_hour, sources()[3]);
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

#[tokio::test]
async fn unchanged_cache_checks_do_no_reconstruction_or_publication() {
    let directory = tempfile::tempdir().unwrap();
    let ctx = crate::app::test_market(directory.path());
    let (rows, mut files) = dense_fixture(6);
    ctx.state.buffer.lock().await.replace_all(rows);
    let mut publication = Publication::new();
    let range = TIME..TIME + 6 * HOUR;
    let now = range.end + 30 * MINUTE;
    let initial = publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(now),
        )
        .await;
    assert_eq!(initial.reconstructed_rows, 360);
    let sequence = ctx.state.research.minutes.committed_sequence();
    let before = ctx
        .state
        .buffer
        .lock()
        .await
        .get_all_data()
        .iter()
        .map(ChartMinute::from)
        .collect::<Vec<_>>();
    let profile = ctx.state.open_interest_profile.lock().await.snapshot();
    let mut receiver = ctx.publisher.live_tx.subscribe();

    for check in 1..=3 {
        // Successful revalidation changes only metadata, not the fingerprint/revision.
        for file in files.values_mut() {
            let mut replacement = file.clone();
            assert!(!replacement
                .revalidate(Some(file), now + check * MINUTE)
                .unwrap());
            *file = replacement;
        }
        assert_eq!(
            publication.apply_cache_scan(&mut files, BTreeMap::new(), now),
            0
        );
        let stats = publication
            .refresh_at(
                &ctx,
                &mut files,
                range.clone(),
                crate::domain::time::UnixMillis(now + check * MINUTE),
            )
            .await;
        assert_eq!(stats, publication::RefreshStats::default());
        assert_eq!(ctx.state.research.minutes.committed_sequence(), sequence);
        assert!(matches!(
            receiver.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }
    assert_eq!(
        ctx.state
            .buffer
            .lock()
            .await
            .get_all_data()
            .iter()
            .map(ChartMinute::from)
            .collect::<Vec<_>>(),
        before
    );
    assert_eq!(
        ctx.state.open_interest_profile.lock().await.snapshot(),
        profile
    );
}

#[tokio::test]
async fn newly_discovered_cache_file_invalidates_only_its_dependent_minutes() {
    let directory = tempfile::tempdir().unwrap();
    let ctx = crate::app::test_market(directory.path());
    let (rows, mut files) = dense_fixture(6);
    ctx.state.buffer.lock().await.replace_all(rows.clone());
    let range = TIME..TIME + 6 * HOUR;
    let now = range.end + 30 * MINUTE;
    let key = (TIME + 2 * HOUR, 0);
    let missing = files.remove(&key).unwrap();
    let mut publication = Publication::new();
    publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(now),
        )
        .await;

    // Exercise the actual disk scan and cache installation path, not just changed().
    save_cache(&cache_path(directory.path(), key.0, key.1), &missing).unwrap();
    let loaded = cache::read_available(
        directory.path(),
        range.start,
        range.end,
        1.0,
        &files.keys().copied().collect(),
    );
    assert_eq!(publication.apply_cache_scan(&mut files, loaded, now), 1);
    let stats = publication
        .refresh_at(
            &ctx,
            &mut files,
            range.clone(),
            crate::domain::time::UnixMillis(now),
        )
        .await;
    assert!(stats.reconstructed_rows > 0 && stats.reconstructed_rows <= 82);
    assert!(stats.published_rows > 0);
    let (mut expected, _) = reconstruct(&rows, &files, range.start, range.end);
    let actual = ctx.state.buffer.lock().await.get_all_data();
    for (expected, actual) in expected.iter_mut().zip(&actual) {
        expected.revisions = actual.revisions;
    }
    assert_eq!(
        actual.iter().map(ChartMinute::from).collect::<Vec<_>>(),
        expected.iter().map(ChartMinute::from).collect::<Vec<_>>()
    );
    assert_eq!(
        publication
            .refresh_at(
                &ctx,
                &mut files,
                range,
                crate::domain::time::UnixMillis(now)
            )
            .await,
        publication::RefreshStats::default()
    );
}

#[tokio::test]
async fn disjoint_repairs_skip_intervening_hours_and_commit_once() {
    let directory = tempfile::tempdir().unwrap();
    let ctx = crate::app::test_market(directory.path());
    let (rows, mut files) = dense_fixture(12);
    let range = TIME..TIME + 12 * HOUR;
    let now = crate::domain::time::UnixMillis(range.end + MINUTE);
    ctx.state.buffer.lock().await.replace_all(rows);
    let mut publication = Publication::new();
    publication
        .refresh_at(&ctx, &mut files, range.clone(), now)
        .await;
    let mut receiver = ctx.publisher.live_tx.subscribe();
    for hour in [TIME + HOUR, TIME + 10 * HOUR] {
        files
            .get_mut(&(hour, 0))
            .unwrap()
            .minutes
            .get_mut(&hour)
            .unwrap()
            .delta += 2.0;
        publication.changed(hour, sources()[0]);
    }
    let stats = publication.refresh_at(&ctx, &mut files, range, now).await;
    assert_eq!(stats.reconstructed_rows, 2 * (11 + 60 + 11));
    assert_eq!(stats.published_rows, 2);
    let patch: serde_json::Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
    assert_eq!(patch["type"], "historical");
    assert_eq!(patch["data"].as_array().unwrap().len(), 2);
    assert!(receiver.try_recv().is_err());
}

#[tokio::test]
async fn advancing_eligibility_reconstructs_only_the_new_hour_and_carry_context() {
    let directory = tempfile::tempdir().unwrap();
    let ctx = crate::app::test_market(directory.path());
    let (rows, mut files) = dense_fixture(7);
    files.retain(|(hour, _), _| *hour < TIME + 6 * HOUR);
    ctx.state.buffer.lock().await.replace_all(rows);
    let mut publication = Publication::new();
    publication
        .refresh_at(
            &ctx,
            &mut files,
            TIME..TIME + 6 * HOUR,
            crate::domain::time::UnixMillis(TIME + 6 * HOUR + 30 * MINUTE),
        )
        .await;
    let stats = publication
        .refresh_at(
            &ctx,
            &mut files,
            TIME..TIME + 7 * HOUR,
            crate::domain::time::UnixMillis(TIME + 7 * HOUR + 30 * MINUTE),
        )
        .await;
    assert_eq!(stats.reconstructed_rows, 71);
}

#[test]
fn legacy_four_venue_archives_cannot_seed_current_oi_or_flow() {
    let mut files = complete_files();
    files.retain(|(_, index), _| sources()[*index].venue < 4);
    let (rows, profile) = reconstruct(&[row(TIME)], &files, TIME, TIME + HOUR);
    assert!(rows[0].trade_delta.is_none());
    assert!(rows[0].open_interest_ohlc.is_none());
    assert!(profile.is_empty());
    assert_eq!(
        rows[0].funding.funding_venues & (Venue::Coinbase.bit() | Venue::Kraken.bit()),
        0
    );

    let mut files = complete_files();
    files.retain(|(_, index), _| sources()[*index].kind != Kind::Retired);
    let (rows, _) = reconstruct(&[row(TIME)], &files, TIME, TIME + HOUR);
    assert_eq!(
        rows[0].trade_delta.unwrap().coverage_mask,
        Venue::TRADE_MASK
    );
    assert!(rows[0].open_interest_ohlc.unwrap().verified());
    assert_eq!(
        rows[0].funding.funding_venues,
        Venue::Hyperliquid.bit() | Venue::Kraken.bit()
    );
}

#[test]
fn archive_band_prices_use_venue_ranges_and_are_independent_of_spot_coverage() {
    let mut files = complete_files();
    files.retain(|(_, index), _| !sources()[*index].spot);
    for (&(_, index), file) in &mut files {
        if sources()[index].kind == Kind::Trades {
            file.minutes.get_mut(&TIME).unwrap().price_range = Some([96.0, 103.0]);
        }
    }
    let build = |files: &BTreeMap<_, _>| {
        reconstruct(&[row(TIME)], files, TIME, TIME + MINUTE)
            .0
            .remove(0)
    };
    let full = build(&files);
    assert!(full.trade_delta.is_none());
    let minute = full.perp_bands.unwrap();
    assert_eq!(minute.certified, Venue::PERP_MASK);
    for b in minute.venues.into_iter().flatten() {
        assert_eq!(
            (b.high, b.low, b.close, b.volume),
            (103.0, 96.0, 100.0, 200.0)
        );
    }
    files
        .get_mut(&(TIME, 0))
        .unwrap()
        .minutes
        .get_mut(&TIME)
        .unwrap()
        .price_range = None;
    let legacy = build(&files).perp_bands.unwrap();
    assert_eq!(legacy.certified, Venue::PERP_MASK & !1);
    assert!(legacy.venues[0].is_none());
    let hl = files.get_mut(&(TIME, 15)).unwrap();
    hl.provider = Provider::CryptoHftData;
    assert_eq!(build(&files).perp_bands.unwrap().certified & 8, 0);
    let hl = files.get_mut(&(TIME, 15)).unwrap();
    hl.provider = Provider::HyperliquidCheckedArchive;
    hl.minutes.get_mut(&TIME).unwrap().incomplete_trades = true;
    assert_eq!(build(&files).perp_bands.unwrap().certified & 8, 0);
    let bybit = sources()
        .iter()
        .position(|s| s.venue == Venue::Bybit as usize && s.kind == Kind::Trades && !s.spot)
        .unwrap();
    files.get_mut(&(TIME, bybit)).unwrap().minutes.remove(&TIME);
    assert_eq!(build(&files).perp_bands.unwrap().certified & 2, 0);
    files.get_mut(&(TIME, bybit)).unwrap().provider = Provider::BybitArchive;
    assert_eq!(build(&files).perp_bands.unwrap().certified & 2, 2);
}

#[test]
fn archive_corrections_reconcile_band_venues_independently_and_survive_storage() {
    use crate::domain::{PerpBandBar, PerpBandMinute};
    use crate::storage::{minute_buffer::MinuteHistory, minutes};
    let candle = |price| PerpBandBar {
        high: price,
        low: price,
        close: price,
        volume: 10.0,
    };
    let mut live = row(TIME);
    let mut inputs = PerpBandMinute {
        certified: 1,
        ..Default::default()
    };
    inputs.venues[0] = Some(candle(98.0));
    inputs.venues[1] = Some(candle(99.0));
    live.perp_bands = Some(Box::new(inputs));
    let mut buffer = MinuteHistory::new();
    buffer.push(live.clone());
    let mut backfill = row(TIME);
    let mut archive = PerpBandMinute {
        certified: 3,
        archived: 3,
        ..Default::default()
    };
    archive.venues[0] = Some(candle(100.0));
    archive.venues[1] = Some(candle(101.0));
    backfill.perp_bands = Some(Box::new(archive));
    buffer.merge_archive(vec![backfill.clone()]);
    buffer.push(live);
    let get = |buffer: &MinuteHistory| buffer.get_all_data().remove(0);
    let merged = get(&buffer);
    let bands = merged.perp_bands.as_ref().unwrap();
    assert_eq!(bands.venues[0].unwrap().close, 98.0);
    assert_eq!(bands.venues[1].unwrap().close, 101.0);
    assert_eq!((bands.certified, bands.archived), (3, 2));
    let directory = tempfile::tempdir().unwrap();
    let path = minutes::minute_rows_path(directory.path(), TIME);
    minutes::append(&path, TIME, TIME + MINUTE, &merged).unwrap();
    assert_eq!(
        minutes::load(&path, TIME).unwrap()[0].perp_bands,
        merged.perp_bands
    );
    backfill.perp_bands = None;
    buffer.merge_archive(vec![backfill]);
    let corrected = get(&buffer);
    let bands = corrected.perp_bands.unwrap();
    assert_eq!(bands.certified, 1);
    assert!(bands.venues[1].is_none());
    assert!(corrected.revisions.trades > merged.revisions.trades);
}

#[test]
fn missing_coinbase_spot_breaks_flow_but_perpetual_metrics_still_publish() {
    let mut files = complete_files();
    let spot = sources()
        .iter()
        .position(|s| s.venue == Venue::Coinbase as usize && s.kind == Kind::Trades && s.spot)
        .unwrap();
    files.remove(&(TIME, spot));
    let (rows, _) = reconstruct(&[row(TIME)], &files, TIME, TIME + HOUR);
    assert!(rows[0].trade_delta.is_none());
    assert!(rows[0].open_interest_ohlc.unwrap().verified());
    assert!(rows[0].funding.funding_rate.is_some());
}

#[test]
fn oi_reconstruction_uses_exactly_the_five_timely_venues() {
    let mut files = complete_files();
    let idx = |venue| {
        sources()
            .iter()
            .position(|s| s.kind == Kind::Oi && s.venue == venue as usize)
            .unwrap()
    };
    assert!(!sources()
        .iter()
        .any(|s| s.venue == Venue::Coinbase as usize && s.kind == Kind::Oi));
    let full = reconstruct(&[row(TIME)], &files, TIME, TIME + HOUR)
        .0
        .remove(0);
    assert_eq!(full.open_interest, 50.0);
    assert!(full.open_interest_ohlc.unwrap().verified());
    files.remove(&(TIME, idx(Venue::Kraken)));
    assert!(reconstruct(&[row(TIME)], &files, TIME, TIME + HOUR).0[0]
        .open_interest_ohlc
        .is_none());
}
