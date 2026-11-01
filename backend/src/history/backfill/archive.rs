use super::*;
fn field<'a>(row: &'a Row, name: &str) -> Option<&'a Field> {
    row.get_column_iter()
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, value)| value)
}
fn string<'a>(row: &'a Row, name: &str) -> Option<&'a str> {
    match field(row, name)? {
        Field::Str(value) => Some(value),
        _ => None,
    }
}
fn number(row: &Row, name: &str) -> Option<f64> {
    let value = match field(row, name)? {
        Field::Str(value) => value.parse().ok()?,
        Field::Double(value) => *value,
        Field::Long(value) => *value as f64,
        _ => return None,
    };
    value.is_finite().then_some(value)
}
fn integer(row: &Row, name: &str) -> Option<u64> {
    match field(row, name)? {
        Field::Long(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}
pub(super) fn timestamp(row: &Row, name: &str) -> Option<u64> {
    let value = integer(row, name)?;
    // Explicitly support the documented millisecond and nanosecond feeds only.
    if value >= 1_000_000_000_000_000_000 {
        Some(value / 1_000_000)
    } else if (1_500_000_000_000..10_000_000_000_000).contains(&value) {
        Some(value)
    } else {
        None
    }
}
fn positive(row: &Row, name: &str) -> Result<f64> {
    number(row, name)
        .filter(|v| *v > 0.0)
        .ok_or_else(|| format!("invalid {name}: {:?}", field(row, name)))
}
pub(super) fn newest(slot: &mut Option<Timed>, value: Timed) {
    if slot.is_none_or(|previous| value.time >= previous.time) {
        *slot = Some(value);
    }
}

pub(super) fn remember_oi(minute: &mut Minute, sample: Timed) {
    newest(&mut minute.oi, sample);
    let slot = crate::domain::premium::sample_slot(sample.time) as u8;
    let entry = minute.oi_samples.entry(slot).or_insert(sample);
    if sample.time >= entry.time {
        *entry = sample;
    }
}

pub(super) fn decode(
    instrument: Instrument,
    bytes: Bytes,
    source_index: usize,
    hour: u64,
    unit: f64,
) -> Result<FileSummary> {
    let reader = SerializedFileReader::new(bytes).map_err(|e| e.to_string())?;
    let metadata = reader.metadata();
    if metadata.file_metadata().num_rows() > 2_000_000
        || metadata
            .row_groups()
            .iter()
            .map(|g| g.total_byte_size())
            .sum::<i64>()
            > 256 * 1024 * 1024
    {
        return Err("archive exceeds decoded size limit".into());
    }
    summarize(
        instrument,
        reader.get_row_iter(None).map_err(|e| e.to_string())?,
        source_index,
        hour,
        unit,
    )
}

pub(super) fn summarize(
    instrument: Instrument,
    rows: impl Iterator<Item = parquet::errors::Result<Row>>,
    source_index: usize,
    hour: u64,
    unit: f64,
) -> Result<FileSummary> {
    let source = sources()[source_index];
    let mut summary = FileSummary {
        version: CACHE_VERSION,
        hour,
        source: source_index,
        unit,
        minutes: BTreeMap::new(),
        liquidations: Vec::new(),
        observations: 0,
    };
    let mut ids = HashMap::new();
    for row in rows {
        let row = row.map_err(|e| e.to_string())?;
        if string(&row, "symbol") != Some(source.symbol(instrument)) {
            return Err("unexpected instrument".into());
        }
        let received = timestamp(&row, "received_time").ok_or("invalid received timestamp")?;
        if !(hour..hour + HOUR).contains(&received) {
            return Err("arrival outside requested hour".into());
        }
        match source.kind {
            Kind::Trades => {
                let time = timestamp(&row, "trade_time").ok_or("invalid trade timestamp")?;
                // A reconnect may replay an earlier hour. Own trades by exchange event hour,
                // so replaying the same ID in a later hourly archive cannot double-count it.
                if time < hour {
                    continue;
                }
                if time >= hour + HOUR || time > received + 5_000 {
                    return Err("future trade timestamp".into());
                }
                let price = positive(&row, "price")?;
                let quantity = positive(&row, "quantity")? * unit;
                let notional = price * quantity;
                if !notional.is_finite() || notional > 10_000_000_000.0 {
                    return Err("invalid trade notional".into());
                }
                let maker = match field(&row, "is_buyer_maker") {
                    Some(Field::Bool(value)) => *value,
                    _ => return Err("missing aggressor side".into()),
                };
                let id = integer(&row, "trade_id").ok_or("missing trade ID")?;
                let fingerprint = (time, price.to_bits(), quantity.to_bits(), maker);
                if let Some(previous) = ids.insert(id, fingerprint) {
                    if previous != fingerprint {
                        return Err("conflicting duplicate trade ID".into());
                    }
                    continue;
                }
                let minute = summary.minutes.entry(time / MINUTE * MINUTE).or_default();
                minute.trade_count = Some(minute.trade_count.unwrap_or(0) + 1);
                minute.delta += if maker { -notional } else { notional };
                minute.volume += notional;
                let range = minute.price_range.get_or_insert([price, price]);
                range[0] = range[0].min(price);
                range[1] = range[1].max(price);
                newest(&mut minute.price, Timed { time, value: price });
                summary.observations += 1;
            }
            Kind::Oi => {
                let Some(value) = number(&row, "sum_open_interest") else {
                    continue;
                };
                let time = timestamp(&row, "timestamp").ok_or("invalid OI timestamp")?;
                if time < hour {
                    continue;
                }
                if time >= hour + HOUR
                    || time > received + 5_000
                    || value <= 0.0
                    || !((value * unit).is_finite())
                    || value * unit > instrument.max_open_interest()
                {
                    return Err("invalid OI sample".into());
                }
                let minute = summary.minutes.entry(time / MINUTE * MINUTE).or_default();
                remember_oi(
                    minute,
                    Timed {
                        time,
                        value: value * unit,
                    },
                );
                summary.observations += 1;
            }
            Kind::Funding => {
                // Price pairs are independent of funding. In particular, do not
                // discard a valid mark/index row merely because funding is null.
                if let (Some(mark), Some(index), Some(time)) = (
                    number(&row, "mark_price"),
                    number(&row, "index_price"),
                    timestamp(&row, "event_time"),
                ) {
                    if time <= received
                        && received - time <= crate::domain::premium::MAX_PRICE_AGE_MS
                    {
                        if let Some(pair) =
                            crate::domain::premium::PremiumObservation::new(mark, index, time, time)
                        {
                            let minute = summary
                                .minutes
                                .entry(received / MINUTE * MINUTE)
                                .or_default();
                            let slot = crate::domain::premium::sample_slot(received) as u8;
                            let entry = minute.premium_samples.entry(slot).or_insert(pair);
                            if pair.mark_time >= entry.mark_time {
                                *entry = pair;
                            }
                            if minute
                                .premium
                                .is_none_or(|old| pair.mark_time >= old.mark_time)
                            {
                                minute.premium = Some(pair);
                            }
                        }
                    }
                }
                let Some(rate) = number(&row, "funding_rate") else {
                    continue;
                };
                if rate.abs() > 0.1 {
                    return Err("invalid funding rate".into());
                }
                // Arrival time avoids OKX's old next-settlement-as-event-time bug.
                let next = timestamp(&row, "next_funding_time").unwrap_or(0);
                let minute = summary
                    .minutes
                    .entry(received / MINUTE * MINUTE)
                    .or_default();
                if minute.funding.is_none_or(|old| received >= old.time) {
                    minute.funding = Some(Funding {
                        time: received,
                        rate,
                        next,
                    });
                }
                summary.observations += 1;
            }
            Kind::Liquidations => {
                let time = timestamp(&row, "trade_time").ok_or("invalid liquidation time")?;
                if time > received + 5_000 || time + 4 * HOUR < hour {
                    continue;
                }
                let price = positive(&row, "average_price")?;
                let quantity = positive(&row, "filled_quantity")? * unit;
                if !(price * quantity).is_finite() || price * quantity > 10_000_000_000.0 {
                    return Err("invalid liquidation notional".into());
                }
                let long = match string(&row, "side") {
                    Some("SELL") => true,
                    Some("BUY") => false,
                    _ => return Err("invalid normalized liquidation side".into()),
                };
                summary.liquidations.push(Liquidation {
                    time,
                    price,
                    quantity,
                    long,
                });
                summary.observations += 1;
            }
        }
    }
    Ok(summary)
}
