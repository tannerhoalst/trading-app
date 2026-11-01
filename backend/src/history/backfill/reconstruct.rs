use super::archive::newest;
use super::*;
use crate::domain::premium::{self, PremiumAverage, SAMPLES_PER_MINUTE, SAMPLE_MS};
fn fresh(sample: Option<Timed>, close: u64, age: u64) -> Option<f64> {
    sample
        .filter(|s| s.time <= close && close - s.time <= age)
        .map(|s| s.value)
}
pub(super) fn reconstruct(
    rows: &[TotalData],
    files: &BTreeMap<(u64, usize), FileSummary>,
    start: u64,
    end: u64,
) -> (Vec<TotalData>, Vec<HistoricalMoment>) {
    let specs = sources();
    // Funding periods are inferred only from consecutive published settlement timestamps.
    // Do not assume today's metadata describes every historical funding interval.
    let mut settlements: [BTreeMap<u64, (u64, u64)>; 4] = Default::default();
    let mut liqs: BTreeMap<u64, (f64, f64, u8)> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for file in files.values() {
        let source = specs[file.source];
        for minute in file.minutes.values() {
            if let Some(f) = minute.funding {
                if f.next > f.time {
                    let bounds = settlements[source.venue]
                        .entry(f.next)
                        .or_insert((f.time, f.time));
                    bounds.0 = bounds.0.min(f.time);
                    bounds.1 = bounds.1.max(f.time);
                }
            }
        }
        for event in &file.liquidations {
            let key = (
                source.venue,
                event.time,
                event.price.to_bits(),
                event.quantity.to_bits(),
                event.long,
            );
            if !seen.insert(key) {
                continue;
            }
            let entry = liqs.entry(event.time / MINUTE * MINUTE).or_default();
            if event.long {
                entry.0 += event.price * event.quantity;
            } else {
                entry.1 += event.price * event.quantity;
            }
            entry.2 |= 1 << source.venue;
        }
    }
    let mut intervals: [BTreeMap<u64, f64>; 4] = Default::default();
    for venue in 0..3 {
        let times: Vec<_> = settlements[venue].keys().copied().collect();
        for pair in times.windows(2) {
            let duration = pair[1] - pair[0];
            // Require observations on both sides of the transition. A missing hour must
            // not turn two four-hour intervals into a supposed eight-hour interval.
            let previous_seen = settlements[venue][&pair[0]].1;
            let next_seen = settlements[venue][&pair[1]].0;
            if [HOUR, 2 * HOUR, 4 * HOUR, 8 * HOUR].contains(&duration)
                && previous_seen + 10 * MINUTE >= pair[0]
                && next_seen <= pair[0] + 10 * MINUTE
            {
                intervals[venue].insert(pair[1], duration as f64 / HOUR as f64);
            }
        }
    }
    let mut output = Vec::new();
    let mut moments = Vec::new();
    let mut prices = [None; 4];
    let mut oi = [None; 4];
    let mut funding: [Option<Funding>; 4] = [None; 4];
    let mut premium = [None; 4];
    let mut premium_weights = [None; 4];
    for original in rows {
        let time = original.candle_open_time * 1_000;
        if time < start || time >= end {
            continue;
        }
        let hour = time / HOUR * HOUR;
        let close = time + MINUTE - 1;
        let mut row = original.clone();
        row.trade_delta = None;
        row.open_interest = 0.0;
        row.open_interest_ohlc = None;
        row.derivatives = Default::default();
        row.provenance.perp_cvd = MetricSource::Unavailable;
        row.provenance.spot_cvd = MetricSource::Unavailable;
        row.provenance.open_interest = MetricSource::Unavailable;
        let mut trade_mask = 0u8;
        let (mut perp, mut spot) = (0.0, 0.0);
        let (mut perp_volume, mut spot_volume) = (0.0, 0.0);
        let mut trade_count = Some(0u64);
        let mut liquidation_mask = 0u8;
        let mut price_slots = [[None; SAMPLES_PER_MINUTE]; 4];
        let mut oi_slots = [[None; SAMPLES_PER_MINUTE]; 4];
        for (index, spec) in specs.iter().enumerate() {
            let Some(file) = files.get(&(hour, index)) else {
                continue;
            };
            let sample = file.minutes.get(&time);
            match spec.kind {
                Kind::Trades if file.observations > 0 => {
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
                        perp += delta;
                        perp_volume += sample.map_or(0.0, |s| s.volume);
                        if let Some(price) = sample.and_then(|s| s.price) {
                            newest(&mut prices[spec.venue], price);
                        }
                    }
                }
                Kind::Oi => {
                    if let Some(sample) = sample {
                        for (&slot, &value) in &sample.oi_samples {
                            if let Some(target) = oi_slots[spec.venue].get_mut(usize::from(slot)) {
                                *target = Some(value);
                            }
                        }
                    }
                    if let Some(value) = sample.and_then(|s| s.oi) {
                        newest(&mut oi[spec.venue], value);
                    }
                }
                Kind::Funding => {
                    if let Some(sample) = sample {
                        for (&slot, &value) in &sample.premium_samples {
                            if let Some(target) = price_slots[spec.venue].get_mut(usize::from(slot))
                            {
                                *target = Some(value);
                            }
                        }
                    }
                    if let Some(value) = sample.and_then(|s| s.funding) {
                        funding[spec.venue] = Some(value);
                    }
                }
                Kind::Liquidations => {
                    liquidation_mask |= 1 << spec.venue;
                }
                _ => {}
            }
        }
        if trade_mask == u8::MAX {
            row.trade_delta = Some(TradeDelta {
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
        let levels: [Option<f64>; 4] = std::array::from_fn(|venue| {
            fresh(
                oi[venue],
                close,
                if venue == 0 { 5 * MINUTE } else { 2 * MINUTE },
            )
        });
        if levels.iter().all(Option::is_some) {
            let total: f64 = levels.iter().flatten().sum();
            row.open_interest = total;
            row.open_interest_ohlc = Some(OpenInterestOhlc::new(total));
            row.provenance.open_interest = MetricSource::HistoricalArchive;
        }
        let mut moment = HistoricalMoment {
            time,
            weight: 0.0,
            weighted_price: 0.0,
        };
        let mut full = true;
        let (mut funding_weight, mut funding_sum) = (0.0, 0.0);
        for venue in 0..4 {
            if let (Some(level), Some(price)) = (levels[venue], fresh(prices[venue], close, MINUTE))
            {
                moment.weight += level;
                moment.weighted_price += level * price;
            } else {
                full = false;
            }
            if let (Some(level), Some(f)) = (levels[venue], funding[venue]) {
                let hours = if venue == 3 {
                    Some(1.0)
                } else {
                    intervals[venue].get(&f.next).copied()
                };
                if let Some(hours) =
                    hours.filter(|_| f.time <= close && close - f.time <= 10 * MINUTE)
                {
                    funding_sum += level * f.rate * 8.0 / hours;
                    funding_weight += level;
                    row.derivatives.funding_venues |= 1 << venue;
                }
            }
        }
        if full {
            moments.push(moment);
        }
        if funding_weight > 0.0 {
            row.derivatives.funding_rate = Some(funding_sum / funding_weight);
        }
        let mut average = PremiumAverage::default();
        for slot in 0..SAMPLES_PER_MINUTE {
            let sample_time = time + (slot as u64 + 1) * SAMPLE_MS - 1;
            for venue in 0..4 {
                if let Some(value) = price_slots[venue][slot] {
                    if premium[venue].is_none_or(|old: premium::PremiumObservation| {
                        value.mark_time >= old.mark_time
                    }) {
                        premium[venue] = Some(value);
                    }
                }
                if let Some(value) = oi_slots[venue][slot] {
                    newest(&mut premium_weights[venue], value);
                }
            }
            let premium_oi = crate::domain::Venue::ALL.map(|venue| {
                let i = venue as usize;
                let value = fresh(
                    premium_weights[i],
                    sample_time,
                    if i == 0 { 5 * MINUTE } else { 2 * MINUTE },
                );
                crate::domain::VenueOpenInterestSnapshot {
                    venue,
                    value_base: value.unwrap_or(0.0),
                    age_ms: premium_weights[i]
                        .and_then(|sample| sample_time.checked_sub(sample.time)),
                    fresh: value.is_some(),
                }
            });
            average.observe(
                sample_time,
                premium::aggregate(sample_time, &premium, &premium_oi),
            );
        }
        average.apply(&mut row.derivatives);
        if let Some(&(long, short, mask)) = liqs.get(&time) {
            row.derivatives.long_liquidations = Some(long);
            row.derivatives.short_liquidations = Some(short);
            row.derivatives.liquidations = Some(long + short);
            row.derivatives.liquidation_venues = mask | liquidation_mask;
        } else if liquidation_mask == 7 {
            row.derivatives.long_liquidations = Some(0.0);
            row.derivatives.short_liquidations = Some(0.0);
            row.derivatives.liquidations = Some(0.0);
            row.derivatives.liquidation_venues = liquidation_mask;
        }
        row.derivatives.liquidation_partial = true;
        output.push(row);
    }
    (output, moments)
}
