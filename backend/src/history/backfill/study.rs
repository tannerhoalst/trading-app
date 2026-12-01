//! Research-only reconstruction from immutable hourly summaries, outside chart retention.
use super::*;
use crate::domain::HistoricalMinute;
use serde_json::json;
use std::io::{BufWriter, Write};

// Pin the rate period using only announcements received by the observation.
fn as_of_intervals(files: &BTreeMap<(u64, usize), FileSummary>) -> [BTreeMap<u64, f64>; VENUES] {
    let mut result: [BTreeMap<u64, f64>; VENUES] = Default::default();
    let mut prior: [Option<Funding>; VENUES] = [None; VENUES];
    for file in files.values() {
        let spec = sources()[file.source];
        if spec.kind != Kind::Funding || spec.venue >= 3 {
            continue;
        }
        let periods = &mut result[spec.venue];
        for f in file
            .minutes
            .values()
            .filter_map(|m| m.funding)
            .filter(|f| f.next > f.time)
        {
            if let Some(old) = prior[spec.venue] {
                if f.time <= old.time {
                    continue;
                }
                let hours = if f.next == old.next {
                    periods.get(&old.time).copied()
                } else {
                    f.next
                        .checked_sub(old.next)
                        .filter(|d| [HOUR, 2 * HOUR, 4 * HOUR, 8 * HOUR].contains(d))
                        .filter(|_| {
                            old.time + 10 * MINUTE >= old.next
                                && (old.next..=old.next + 10 * MINUTE).contains(&f.time)
                        })
                        .map(|d| d as f64 / HOUR as f64)
                };
                if let Some(v) = hours {
                    periods.insert(f.time, v);
                }
            }
            prior[spec.venue] = Some(f);
        }
    }
    result
}

pub(super) fn observed_trade(file: &FileSummary, time: u64) -> bool {
    let spec = sources()[file.source];
    let sample = file.minutes.get(&time);
    if sample.is_some_and(|m| {
        m.finalized_fills.is_some() && !m.incomplete_trades && m.trade_count.is_some()
    }) {
        return true;
    }
    file.provider != Provider::SqdFinalizedFills
        && file.provider != Provider::Legacy
        && (!spec.hyperliquid_perp() || file.provider == Provider::HyperliquidCheckedArchive)
        && (file.observations > 0 || file.confirmed_empty())
        && file
            .minutes
            .get(&time)
            .map_or(file.official(), |m| !m.incomplete_trades)
}

pub(crate) async fn run(config: &crate::config::Config, args: &[String]) -> Result<()> {
    let [from, to, output, directory, mode] = args else {
        return Err(
            "usage: study-minutes FROM_MS TO_MS OUTPUT_DIRECTORY CACHE_DIRECTORY offline|fetch"
                .into(),
        );
    };
    let start = from.parse::<u64>().map_err(|_| "invalid start")?;
    let end = to.parse::<u64>().map_err(|_| "invalid end")?;
    let now = Utc::now().timestamp_millis() as u64;
    if start % HOUR != 0
        || end % HOUR != 0
        || end <= start
        || end > now
        || !matches!(mode.as_str(), "offline" | "fetch")
    {
        return Err("expected completed UTC hours and offline or fetch mode".into());
    }
    let instrument = Instrument::Bitcoin;
    let mut market = config.binance.clone();
    market.symbol = instrument.symbol().into();
    let directory = Path::new(directory);
    let local = config
        .storage
        .market_directory(instrument)
        .join("indicator-backfill-v1");
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let unit = match cache::cached_contract_size(directory, end)
        .or_else(|| cache::cached_contract_size(&local, end))
    {
        Some(value) => value,
        None if mode == "fetch" => contract_size(instrument, &client).await?,
        None => {
            return Err("offline reconstruction requires cached BTC OKX contract metadata".into())
        }
    };
    let writer = |name| {
        std::fs::File::create_new(Path::new(output).join(name))
            .map(BufWriter::new)
            .map_err(|e| e.to_string())
    };
    let mut rows = writer("minutes.jsonl")?;
    let mut evidence = writer("minute-sources.jsonl")?;
    let mut downloader = providers::Downloader::default();
    let mut fills = study_fills::History::default();
    let mut files = BTreeMap::new();
    // Earlier funding announcements establish a venue's first observed settlement interval.
    for hour in (start.saturating_sub(9 * HOUR)..end).step_by(HOUR as usize) {
        files.retain(|&(h, _), _| h + 9 * HOUR >= hour);
        for (id, spec) in sources().iter().copied().enumerate() {
            if spec.kind == Kind::Retired || (hour + HOUR < start && spec.kind != Kind::Funding) {
                continue;
            }
            let scale = spec.unit(unit);
            let path = cache::cache_path(directory, hour, id);
            let mut file = cache::read_cache(&path, hour, id, scale);
            if file.is_none() {
                if let Some(local_file) =
                    cache::read_cache(&cache::cache_path(&local, hour, id), hour, id, scale)
                {
                    file = Some(cache::commit(&path, local_file, None, false)?.0);
                }
            }
            let recover = file.as_ref().is_none_or(|f| {
                spec.hyperliquid_perp()
                    && !f.minutes.values().any(|m| m.finalized_fills.is_some())
                    && (hour..hour + HOUR)
                        .step_by(MINUTE as usize)
                        .any(|t| !observed_trade(f, t))
            });
            let mut error = None;
            if recover && mode == "fetch" {
                downloader.hyperliquid.study_day = Some(hour / (24 * HOUR) * (24 * HOUR));
                let retrieved = if spec.hyperliquid_perp() {
                    downloader
                        .hyperliquid_perp(&client, id, hour, instrument, file.clone(), None)
                        .await
                } else {
                    downloader
                        .download(&client, id, hour, scale, &market, None)
                        .await
                };
                match retrieved {
                    Ok(Some(candidate))
                        if file
                            .as_ref()
                            .is_none_or(|old| candidate.band_gaps() <= old.band_gaps()) =>
                    {
                        let revision = file.as_ref().map(FileSummary::revision);
                        file = Some(cache::commit(&path, candidate, revision, false)?.0);
                    }
                    Err(e) => error = Some(e),
                    _ => {}
                }
            }
            if mode == "fetch"
                && spec.venue == Venue::Hyperliquid as usize
                && spec.kind == Kind::Trades
                && file.as_ref().is_none_or(|f| {
                    (hour..hour + HOUR)
                        .step_by(MINUTE as usize)
                        .any(|t| !observed_trade(f, t))
                })
            {
                // Keep successful buckets even when the next one is unavailable.
                let mut candidate = file.clone().unwrap_or_else(|| FileSummary {
                    version: CACHE_VERSION,
                    hour,
                    source: id,
                    unit: scale,
                    minutes: Default::default(),
                    observations: 0,
                    provider: Provider::SqdFinalizedFills,
                    validation: Default::default(),
                });
                let before = candidate.fingerprint()?;
                error = fills
                    .repair(&client, instrument, &mut candidate)
                    .await
                    .err();
                if candidate.fingerprint()? != before {
                    let revision = file.as_ref().map(FileSummary::revision);
                    file = Some(cache::commit(&path, candidate, revision, false)?.0);
                }
            }
            let trade_gap_minutes = (spec.kind == Kind::Trades).then(|| {
                (hour..hour + HOUR)
                    .step_by(MINUTE as usize)
                    .filter(|&time| !file.as_ref().is_some_and(|f| observed_trade(f, time)))
                    .count()
            });
            let fills_evidence = file
                .iter()
                .flat_map(|f| f.minutes.values())
                .filter_map(|m| m.finalized_fills.as_ref())
                .map(|r| (r.start_ms, r))
                .collect::<BTreeMap<_, _>>();
            let provenance = file
                .as_ref()
                .map(|f| -> Result<_> {
                    Ok(json!({"provider": f.provider, "sha256": f.fingerprint()?,
                    "observations": f.observations, "unit": scale}))
                })
                .transpose()?;
            let mut record = json!({"hour_ms": hour, "source": id, "exchange": spec.exchange(),
                "kind": spec.name(), "trade_gap_minutes": trade_gap_minutes,
                "summary": provenance, "error": error});
            if !fills_evidence.is_empty() {
                record["sqd_finalized_fills"] = json!(fills_evidence);
            }
            writeln!(evidence, "{record}").map_err(|e| e.to_string())?;
            if let Some(file) = file {
                files.insert((hour, id), file);
            }
        }
        if hour < start {
            continue;
        }
        // The previous hour supplies causal opening OI and the latest known funding mark.
        let context = hour.saturating_sub(HOUR);
        let candles: Vec<_> = [context, hour]
            .into_iter()
            .filter_map(|h| files.get(&(h, 0)))
            .filter(|f| f.provider == Provider::BinanceRest)
            .flat_map(|f| f.minutes.iter())
            .filter_map(|(&t, m)| {
                Some(HistoricalMinute {
                    open_time_ms: t,
                    candle: m.candle.clone()?,
                })
            })
            .collect();
        let mut seed = crate::history::bootstrap::price_rows(&candles, context);
        // No local candle verification clock exists in historical simulation.
        for row in &mut seed {
            row.candle_checked_at_ms = 0;
        }
        let intervals = as_of_intervals(&files);
        let (minutes, _) =
            reconstruct::reconstruct_rows(&seed, &files, context, hour + HOUR, &intervals, true);
        for row in minutes
            .into_iter()
            .filter(|r| r.candle_open_time_secs * 1000 >= hour)
        {
            let time = row.candle_open_time_secs * 1000;
            let missing: Vec<_> = sources()
                .iter()
                .enumerate()
                .filter(|(_, s)| s.kind == Kind::Trades)
                .filter(|(id, _)| {
                    !files
                        .get(&(hour, *id))
                        .is_some_and(|f| observed_trade(f, time))
                })
                .map(|(_, s)| s.exchange())
                .collect();
            writeln!(
                rows,
                "{}",
                json!({"row":row,"price_source":"binance_rest","missing_trade_sources":missing})
            )
            .map_err(|e| e.to_string())?;
        }
    }
    rows.flush()
        .and_then(|()| evidence.flush())
        .map_err(|e| e.to_string())
}
