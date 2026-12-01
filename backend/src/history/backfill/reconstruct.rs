use super::archive::newest;
use super::*;
fn fresh(sample: Option<Timed>, close: u64, age: u64) -> Option<f64> {
    sample
        .filter(|s| s.time <= close && close - s.time <= age)
        .map(|s| s.value)
}
fn oi_age(venue: usize) -> u64 {
    if venue == Venue::Binance as usize {
        5 * MINUTE
    } else {
        2 * MINUTE
    }
}

#[cfg(test)]
pub(super) fn reconstruct(
    rows: &[TotalData],
    files: &BTreeMap<(u64, usize), FileSummary>,
    start: u64,
    end: u64,
) -> (Vec<TotalData>, Vec<HistoricalMoment>) {
    let intervals = funding_intervals(files);
    reconstruct_with_intervals(rows, files, start, end, &intervals.hours)
}

pub(super) fn reconstruct_with_intervals(
    rows: &[TotalData],
    files: &BTreeMap<(u64, usize), FileSummary>,
    start: u64,
    end: u64,
    intervals: &[BTreeMap<u64, f64>; VENUES],
) -> (Vec<TotalData>, Vec<HistoricalMoment>) {
    reconstruct_rows(rows, files, start, end, intervals, false)
}

// Archive training needs an observed opening level and the interval known at each
// funding update. The chart retains its existing reconstructed display policy.
pub(super) fn reconstruct_rows(
    rows: &[TotalData],
    files: &BTreeMap<(u64, usize), FileSummary>,
    start: u64,
    end: u64,
    intervals: &[BTreeMap<u64, f64>; VENUES],
    historical_study: bool,
) -> (Vec<TotalData>, Vec<HistoricalMoment>) {
    let specs = sources();
    let mut output = Vec::new();
    let mut moments = Vec::new();
    let mut prices = [None; VENUES];
    let mut oi = [None; VENUES];
    let mut funding: [Option<Funding>; VENUES] = [None; VENUES];
    for original in rows {
        let time = original.candle_open_time_secs * 1_000;
        if time < start || time >= end {
            continue;
        }
        let hour = time / HOUR * HOUR;
        let close = time + MINUTE - 1;
        let mut opening = std::array::from_fn(|v| fresh(oi[v], time, oi_age(v)));
        let mut row = original.clone();
        row.oi_five_minute = None;
        row.trade_delta = None;
        row.open_interest = 0.0;
        row.open_interest_ohlc = None;
        row.funding = Default::default();
        row.provenance.funding = MetricSource::Unavailable;
        row.provenance.perp_cvd = MetricSource::Unavailable;
        row.provenance.spot_cvd = MetricSource::Unavailable;
        row.provenance.open_interest = MetricSource::Unavailable;
        let mut band_minute = crate::domain::PerpBandMinute::default();
        let mut trade_mask = 0u16;
        let (mut perp, mut spot) = (0.0, 0.0);
        let (mut perp_volume, mut spot_volume) = (0.0, 0.0);
        let mut trade_count = Some(0u64);
        for (index, spec) in specs.iter().enumerate() {
            let Some(file) = files.get(&(hour, index)) else {
                continue;
            };
            let sample = file.minutes.get(&time);
            match spec.kind {
                Kind::Trades => {
                    let observed = if historical_study {
                        study::observed_trade(file, time)
                    } else {
                        (file.observations > 0 || file.confirmed_empty())
                            && (!spec.hyperliquid_perp()
                                || file.provider == Provider::HyperliquidCheckedArchive)
                            && !sample.is_some_and(|m| m.incomplete_trades)
                    };
                    if !observed {
                        continue;
                    }
                    let delta = sample.map_or(0.0, |s| s.delta);
                    let valid_price = sample
                        .and_then(|s| s.price)
                        .is_none_or(|p| (p.value / row.candle.close - 1.0).abs() <= 0.20);
                    let valid_range = sample.and_then(|s| s.price_range).is_none_or(|range| {
                        range[0] >= row.candle.low * 0.8 && range[1] <= row.candle.high * 1.2
                    });
                    // Independent exchange-owned candle volume detects missing/duplicate Binance
                    // executions and incorrect units. Other venues use the BTC price envelope.
                    let volume_matches = spec.venue != 0
                        || spec.spot
                        || original.provenance.candle != MetricSource::FuturesKline
                        || (sample.map_or(0.0, |s| s.volume) - row.candle.volume).abs()
                            <= (row.candle.volume * 0.01).max(1.0);
                    if !valid_price || !valid_range || !volume_matches {
                        continue;
                    }
                    trade_mask |= 1 << (spec.venue * 2 + usize::from(spec.spot));
                    trade_count = trade_count.and_then(|total| {
                        sample
                            .map_or(Some(0), |s| s.trade_count)
                            .and_then(|count| total.checked_add(count))
                    });
                    if spec.spot {
                        spot += delta;
                        spot_volume += sample.map_or(0.0, |s| s.volume);
                    } else {
                        let bar = sample.and_then(|m| {
                            if let Some(c) = &m.candle {
                                Some(crate::domain::PerpBandBar {
                                    high: c.high,
                                    low: c.low,
                                    close: c.close,
                                    volume: c.volume,
                                })
                            } else {
                                let [low, high] = m.price_range?;
                                Some(crate::domain::PerpBandBar {
                                    high,
                                    low,
                                    close: m.price?.value,
                                    volume: m.volume,
                                })
                            }
                        });
                        // A hole in a third-party or legacy capture cannot certify zero trades.
                        let known_zero =
                            sample.map_or_else(|| file.official(), |m| m.volume == 0.0);
                        if known_zero || bar.is_some() {
                            band_minute.venues[spec.venue] = bar.filter(|c| c.volume > 0.0);
                            band_minute.certified |= 1 << spec.venue;
                            band_minute.archived |= 1 << spec.venue;
                        }
                        perp += delta;
                        perp_volume += sample.map_or(0.0, |s| s.volume);
                        if let Some(price) = sample.and_then(|s| s.price) {
                            newest(&mut prices[spec.venue], price);
                        }
                    }
                }
                Kind::Oi => {
                    if let Some(value) = sample.and_then(|s| s.oi) {
                        if value.time == time {
                            opening[spec.venue] = Some(value.value);
                        }
                        newest(&mut oi[spec.venue], value);
                    }
                }
                Kind::Funding => {
                    if let Some(value) = sample.and_then(|s| s.funding) {
                        funding[spec.venue] = Some(value);
                    }
                }

                _ => {}
            }
        }
        row.perp_bands = (band_minute.certified != 0).then(|| Box::new(band_minute));
        if trade_mask == crate::domain::Venue::TRADE_MASK {
            row.trade_delta = Some(TradeDelta {
                universe_mask: crate::domain::Venue::TRADE_MASK,
                coverage_mask: trade_mask,
                finalized: true,
                perp,
                spot,
                perp_volume: Some(perp_volume),
                spot_volume: Some(spot_volume),
                trade_count,
                complete: false,
            });
            row.provenance.perp_cvd = MetricSource::HistoricalArchive;
            row.provenance.spot_cvd = MetricSource::HistoricalArchive;
        }
        let levels: [Option<f64>; VENUES] = std::array::from_fn(|v| fresh(oi[v], close, oi_age(v)));
        let sum = |values: &[Option<f64>; VENUES]| {
            Venue::PERP_VENUES
                .iter()
                .map(|v| values[*v as usize])
                .sum::<Option<f64>>()
        };
        if let Some(total) = sum(&levels) {
            row.open_interest = total;
            let open = sum(&opening);
            let mut candle = OpenInterestOhlc::new(open.unwrap_or(total));
            candle.observe(total);
            candle.coverage_complete = !historical_study || open.is_some();
            row.open_interest_ohlc = Some(candle);
            row.provenance.open_interest = MetricSource::HistoricalArchive;
        }
        let mut moment = HistoricalMoment {
            time,
            weight: 0.0,
            weighted_price: 0.0,
        };
        let mut full = true;
        let (mut funding_weight, mut funding_sum) = (0.0, 0.0);
        for member in Venue::PERP_VENUES {
            let venue = member as usize;
            if let (Some(level), Some(price)) = (levels[venue], fresh(prices[venue], close, MINUTE))
            {
                moment.weight += level;
                moment.weighted_price += level * price;
            } else {
                full = false;
            }
            if let (Some(level), Some(f)) = (levels[venue], funding[venue]) {
                let hours = if matches!(member, Venue::Hyperliquid | Venue::Kraken) {
                    Some(1.0)
                } else {
                    intervals[venue]
                        .get(&if historical_study { f.time } else { f.next })
                        .copied()
                };
                if let Some(hours) =
                    hours.filter(|_| f.time <= close && close - f.time <= 10 * MINUTE)
                {
                    funding_sum += level * f.rate * 8.0 / hours;
                    funding_weight += level;
                    row.funding.funding_venues |= 1 << venue;
                }
            }
        }
        if full {
            moments.push(moment);
        }
        if funding_weight > 0.0 {
            row.provenance.funding = MetricSource::HistoricalArchive;
            row.funding.funding_rate = Some(funding_sum / funding_weight);
        }
        output.push(row);
    }
    (output, moments)
}

/// Only settlement-interval changes can invalidate funding far outside the changed hour.
#[derive(Default)]
pub(super) struct FundingIntervals {
    pub hours: [BTreeMap<u64, f64>; VENUES],
    // Minute slots referencing each inferred settlement, including its first and last use.
    pub uses: [BTreeMap<u64, (u64, u64)>; VENUES],
}

pub(super) fn funding_intervals(files: &BTreeMap<(u64, usize), FileSummary>) -> FundingIntervals {
    let specs = sources();
    // Funding periods are inferred only from consecutive published settlement timestamps.
    // Do not assume today's metadata describes every historical funding interval.
    let mut settlements: [BTreeMap<u64, (u64, u64)>; VENUES] = Default::default();
    let mut intervals = FundingIntervals::default();
    for file in files
        .values()
        .filter(|file| specs[file.source].kind == Kind::Funding && specs[file.source].venue < 3)
    {
        let source = specs[file.source];
        for (&slot, minute) in &file.minutes {
            if let Some(f) = minute.funding {
                let usage = intervals.uses[source.venue]
                    .entry(f.next)
                    .or_insert((slot, slot));
                usage.0 = usage.0.min(slot);
                usage.1 = usage.1.max(slot);
                if f.next > f.time {
                    let bounds = settlements[source.venue]
                        .entry(f.next)
                        .or_insert((f.time, f.time));
                    bounds.0 = bounds.0.min(f.time);
                    bounds.1 = bounds.1.max(f.time);
                }
            }
        }
    }
    for (venue, observed) in settlements.iter().enumerate().take(3) {
        let times: Vec<_> = observed.keys().copied().collect();
        for pair in times.windows(2) {
            let duration = pair[1] - pair[0];
            // Require observations on both sides of the transition. A missing hour must
            // not turn two four-hour intervals into a supposed eight-hour interval.
            let previous_seen = observed[&pair[0]].1;
            let next_seen = observed[&pair[1]].0;
            if [HOUR, 2 * HOUR, 4 * HOUR, 8 * HOUR].contains(&duration)
                && previous_seen + 10 * MINUTE >= pair[0]
                && next_seen <= pair[0] + 10 * MINUTE
            {
                intervals.hours[venue].insert(pair[1], duration as f64 / HOUR as f64);
            }
        }
    }
    intervals
}
