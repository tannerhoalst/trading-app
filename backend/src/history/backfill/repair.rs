//! Finite, resumable recovery of the retained perpetual trade inputs.
use super::*;

struct Feed {
    market: crate::config::BinanceConfig,
    directory: PathBuf,
    source: usize,
    spec: Source,
    local_journal: bool,
}

impl Feed {
    async fn run(
        &self,
        client: &reqwest::Client,
        hours: impl Iterator<Item = u64>,
    ) -> Result<usize> {
        let instrument = self.market.instrument();
        let unit = if self.spec.venue == Venue::Okx as usize {
            contract_size(instrument, client).await.or_else(|error| {
                cached_contract_size(&self.directory, Utc::now().timestamp_millis() as u64)
                    .ok_or(error)
            })?
        } else {
            1.0
        };
        let mut provider = providers::Downloader::default();
        let (mut reused, mut recovered, mut missing, mut incomplete_minutes) = (0, 0, 0, 0);
        let mut gaps = BTreeSet::new();
        for hour in hours {
            let path = cache_path(&self.directory, hour, self.source);
            let old = cache::read_cache(&path, hour, self.source, unit);
            let expected = old.as_ref().map(FileSummary::revision);
            let is_hyperliquid = self.spec.hyperliquid_perp();
            if old.as_ref().is_some_and(|f| {
                f.band_gaps() == 0
                    && (!is_hyperliquid
                        || (f.provider == Provider::HyperliquidCheckedArchive
                            && !f.due(Utc::now().timestamp_millis() as u64)))
            }) {
                reused += 1;
                continue;
            }
            let result = if is_hyperliquid {
                provider
                    .hyperliquid_perp(client, self.source, hour, instrument, old, None)
                    .await
            } else {
                provider
                    .download(client, self.source, hour, unit, &self.market, None)
                    .await
            };
            match result {
                Ok(Some(file)) if file.observations > 0 || file.confirmed_empty() => {
                    let (saved, changed) = cache::commit(&path, file, expected, false)?;
                    incomplete_minutes += saved.band_gaps();
                    if self.local_journal && is_hyperliquid {
                        gaps.extend(
                            saved
                                .minutes
                                .iter()
                                .filter(|(_, m)| m.incomplete_trades)
                                .map(|(&t, _)| t),
                        );
                    }
                    if changed {
                        recovered += 1;
                    } else {
                        reused += 1;
                    }
                }
                result => {
                    missing += 1;
                    if missing <= 3 {
                        eprintln!(
                            "{} {} {hour}: {}",
                            instrument.symbol(),
                            self.spec.exchange(),
                            result.err().unwrap_or_else(|| "archive unavailable".into())
                        );
                    }
                }
            }
        }
        if !gaps.is_empty() {
            let root = self
                .directory
                .parent()
                .ok_or("invalid market cache path")?
                .to_owned();
            let local =
                tokio::task::spawn_blocking(move || local_minutes(&root, instrument, &gaps))
                    .await
                    .map_err(|e| e.to_string())??;
            for (hour, minutes) in local {
                let path = cache_path(&self.directory, hour, self.source);
                if let Some(mut file) = cache::read_cache(&path, hour, self.source, unit) {
                    let expected = file.revision();
                    let before = file.band_gaps();
                    if provider.hyperliquid.restore_verified(&mut file, &minutes) != 0 {
                        let (saved, _) = cache::commit(&path, file, Some(expected), false)?;
                        incomplete_minutes = incomplete_minutes
                            .saturating_sub(before.saturating_sub(saved.band_gaps()));
                    }
                }
            }
        }
        println!("{} {}: {reused} reused, {recovered} recovered, {missing} unavailable; {incomplete_minutes} missing minutes in available hours",
            instrument.symbol(), self.spec.exchange());
        Ok(missing * 60 + incomplete_minutes)
    }
}

/// Scope the optional journal pass to unverified minutes. Visit each committed log
/// once, deduplicating executions common to two collector sessions or generations.
fn local_minutes(
    root: &Path,
    instrument: Instrument,
    wanted: &BTreeSet<u64>,
) -> Result<BTreeMap<u64, BTreeMap<u64, Minute>>> {
    use crate::storage::journal::{self, Event};
    let mut hours: BTreeMap<u64, BTreeMap<u64, Minute>> = BTreeMap::new();
    let mut ids = HashMap::new();
    for location in ["research/events", "research/six-venues/events"] {
        let directory = root.join(location);
        if !directory.is_dir() {
            continue;
        }
        journal::visit(&directory, instrument.symbol(), u64::MAX, |record| {
            let Event::Trade { trade } = record.event else {
                return Ok(());
            };
            let time = trade.timestamp_ms;
            let slot = time / MINUTE * MINUTE;
            if trade.venue != Venue::Hyperliquid
                || trade.market != crate::domain::MarketKind::Perpetual
                || !wanted.contains(&slot)
                || !trade.is_valid()
                || trade.count != 1
            {
                return Ok(());
            }
            let Some(id) = trade.id else { return Ok(()) };
            let fingerprint = (
                trade.price.to_bits(),
                trade.quantity_base.to_bits(),
                trade.is_buy,
            );
            if let Some(previous) = ids.insert((time, id), fingerprint) {
                return if previous == fingerprint {
                    Ok(())
                } else {
                    Err("conflicting journal trade".into())
                };
            }
            let m = hours
                .entry(time / HOUR * HOUR)
                .or_default()
                .entry(slot)
                .or_default();
            m.journal_trades = true;
            m.trade_count = Some(m.trade_count.unwrap_or(0) + 1);
            let notional = trade.price * trade.quantity_base;
            m.volume += notional;
            m.delta += if trade.is_buy { notional } else { -notional };
            let range = m.price_range.get_or_insert([trade.price, trade.price]);
            range[0] = range[0].min(trade.price);
            range[1] = range[1].max(trade.price);
            archive::newest(
                &mut m.price,
                Timed {
                    time,
                    value: trade.price,
                },
            );
            Ok(())
        })?;
    }
    Ok(hours)
}

pub(crate) async fn run(
    config: &crate::config::Config,
    hours: Option<u64>,
    local_journal: bool,
) -> Result<()> {
    let now = Utc::now().timestamp_millis() as u64;
    let end = queue::end(now);
    let start = source_start(now, Kind::Trades)
        .max(end.saturating_sub(hours.unwrap_or(u64::MAX).saturating_mul(HOUR)));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let mut workers = tokio::task::JoinSet::new();
    for &instrument in &config.markets {
        let mut market = config.binance.clone();
        market.symbol = instrument.symbol().into();
        let directory = config
            .storage
            .market_directory(instrument)
            .join("indicator-backfill-v1");
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let removed = cache::prune(&directory, now).map_err(|e| e.to_string())?;
        println!(
            "{} removed {removed} expired or retired summaries",
            instrument.symbol()
        );
        for (source, spec) in sources()
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, s)| !s.spot && s.kind == Kind::Trades)
        {
            // Each busy BTC hour is several large paginated responses. Overlap their
            // network latency while sharing the same process-wide exchange rate limit.
            let streams = if [Venue::Coinbase as usize, Venue::Kraken as usize]
                .contains(&spec.venue)
                && instrument == Instrument::Bitcoin
            {
                3
            } else {
                1
            };
            for stream in 0..streams {
                let feed = Feed {
                    source,
                    spec,
                    local_journal,
                    market: market.clone(),
                    directory: directory.clone(),
                };
                let client = client.clone();
                workers.spawn(async move {
                    let hours = (0..(end - start) / HOUR)
                        .rev()
                        .skip(stream)
                        .step_by(streams)
                        .map(|n| start + n * HOUR);
                    feed.run(&client, hours).await
                });
            }
        }
    }
    let mut gaps = 0;
    let mut errors = Vec::new();
    while let Some(result) = workers.join_next().await {
        match result {
            Ok(Ok(missing)) => gaps += missing,
            Ok(Err(error)) => errors.push(error),
            Err(error) => errors.push(error.to_string()),
        }
    }
    if gaps != 0 {
        errors.push(format!("{gaps} perpetual venue-minutes remain unavailable"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(", "))
    }
}
