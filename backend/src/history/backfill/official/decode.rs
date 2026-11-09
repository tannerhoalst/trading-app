use super::*;
use std::io::{Cursor, Read};

const MAX_DECODED: usize = 1024 * 1024 * 1024;
const MAX_ROWS: usize = 8_000_000;
const MAX_HOUR_IDS: usize = 2_000_000;

/// Bound expansion and individual records before the CSV parser allocates their fields.
struct Bounded<R> {
    inner: R,
    bytes: usize,
    line: usize,
    quoted: bool,
}
impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.bytes += count;
        if self.bytes > MAX_DECODED {
            return Err(std::io::Error::other("daily archive expansion limit"));
        }
        for &byte in &buf[..count] {
            if byte == b'"' {
                self.quoted = !self.quoted;
            }
            self.line = if byte == b'\n' && !self.quoted {
                0
            } else {
                self.line + 1
            };
            if self.line > 4096 {
                return Err(std::io::Error::other("daily archive record limit"));
            }
        }
        Ok(count)
    }
}

pub(super) fn compressed(
    bytes: &[u8],
    source: usize,
    start: u64,
    unit: f64,
    instrument: Instrument,
    cancel: &AtomicBool,
) -> Result<BTreeMap<u64, FileSummary>> {
    let spec = sources()[source];
    if bytes.len() > MAX_DOWNLOAD {
        return Err("daily archive download limit".into());
    }
    if spec.venue == 1 {
        // MultiGzDecoder checks the trailer/CRC and rejects trailing garbage as well.
        csv(
            flate2::read::MultiGzDecoder::new(bytes),
            source,
            start,
            unit,
            instrument,
            cancel,
        )
    } else {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        if archive.len() != 1 {
            return Err("expected one CSV in daily ZIP".into());
        }
        let file = archive.by_index(0).map_err(|e| e.to_string())?;
        let expected = format!("{}-trades-{}.csv", spec.symbol(instrument), date(start, 2));
        if file.name().map_err(|e| e.to_string())? != expected || file.size() > MAX_DECODED as u64 {
            return Err("unexpected daily ZIP entry or size".into());
        }
        // Read through EOF to validate the ZIP CRC; never extract paths to disk.
        csv(file, source, start, unit, instrument, cancel)
    }
}

fn seconds_to_ms(value: &str) -> Result<u64> {
    let (seconds, fraction) = value.split_once('.').unwrap_or((value, ""));
    if seconds.is_empty()
        || !seconds.bytes().all(|c| c.is_ascii_digit())
        || fraction.len() > 9
        || !fraction.bytes().all(|c| c.is_ascii_digit())
    {
        return Err("invalid Bybit seconds timestamp".into());
    }
    let seconds = seconds
        .parse::<u64>()
        .map_err(|_| "invalid Bybit seconds")?;
    let mut millis = 0;
    for index in 0..3 {
        millis = millis * 10
            + fraction
                .as_bytes()
                .get(index)
                .map_or(0, |c| u64::from(c - b'0'));
    }
    seconds
        .checked_mul(1_000)
        .and_then(|s| s.checked_add(millis))
        .ok_or_else(|| "Bybit timestamp overflow".into())
}

fn positive(value: &str) -> Result<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| "invalid trade price/size".into())
}

pub(super) fn csv(
    reader: impl Read,
    source: usize,
    start: u64,
    unit: f64,
    instrument: Instrument,
    cancel: &AtomicBool,
) -> Result<BTreeMap<u64, FileSummary>> {
    let spec = sources()[source];
    if spec.kind != Kind::Trades
        || !matches!(spec.venue, 1 | 2)
        || !unit.is_finite()
        || unit <= 0.0
        || (spec.venue == 1 || spec.spot) && unit != 1.0
    {
        return Err("invalid official trade source/units".into());
    }
    let mut reader = csv::ReaderBuilder::new().from_reader(Bounded {
        inner: reader,
        bytes: 0,
        line: 0,
        quoted: false,
    });
    // OKX documents legacy bilingual headers. Keep only their English identifier;
    // arbitrary aliases are deliberately not guessed.
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|s| {
            s.rsplit(['(', '（'])
                .next()
                .unwrap_or(s)
                .trim_end_matches([')', '）'])
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .collect();
    if headers.iter().collect::<BTreeSet<_>>().len() != headers.len() {
        return Err("duplicate CSV headers".into());
    }
    let column = |name: &str| {
        headers
            .iter()
            .position(|h| h == name)
            .ok_or_else(|| format!("missing archive column {name}"))
    };
    let (timestamp, id, quantity, symbol) = if spec.venue == 2 {
        (
            column("created_time")?,
            column("trade_id")?,
            column("size")?,
            Some(column("instrument_name")?),
        )
    } else if spec.spot {
        (column("timestamp")?, column("id")?, column("volume")?, None)
    } else {
        (
            column("timestamp")?,
            column("trdmatchid")?,
            column("size")?,
            Some(column("symbol")?),
        )
    };
    let price_col = column("price")?;
    let side_col = column("side")?;
    let mut hours = BTreeMap::<u64, FileSummary>::new();
    let mut ids = HashMap::new();
    let mut current_hour = start;
    let mut numeric_id = None;
    let mut record = csv::StringRecord::new();
    let mut rows = 0;
    while reader.read_record(&mut record).map_err(|e| e.to_string())? {
        rows += 1;
        if rows > MAX_ROWS || cancel.load(Ordering::Relaxed) {
            return Err("daily decoding cancelled or row limit exceeded".into());
        }
        if record.as_slice().len() > 4096 {
            return Err("oversized CSV record".into());
        }
        let get = |index| record.get(index).ok_or("missing trade field");
        if let Some(symbol) = symbol {
            if get(symbol)? != spec.symbol(instrument) {
                return Err("unexpected trade instrument".into());
            }
        }
        let time = if spec.venue == 1 && !spec.spot {
            seconds_to_ms(get(timestamp)?)?
        } else {
            get(timestamp)?
                .parse::<u64>()
                .map_err(|_| "invalid trade milliseconds")?
        };
        if !(start..start + DAY).contains(&time) {
            return Err("trade outside requested exchange day".into());
        }
        let hour = time / HOUR * HOUR;
        // Files must progress by event hour. This bounds deduplication memory and rejects
        // old-hour replays instead of silently counting them twice. Within-hour disorder is OK.
        if hour < current_hour {
            return Err("daily trades regress to an earlier hour".into());
        }
        if hour != current_hour {
            ids.clear();
            current_hour = hour;
        }
        let id = get(id)?;
        if id.is_empty() || id.len() > 64 {
            return Err("invalid trade ID".into());
        }
        let price = positive(get(price_col)?)?;
        let quantity = positive(get(quantity)?)? * unit;
        let notional = price * quantity;
        if !notional.is_finite() || notional <= 0.0 || notional > 10_000_000_000.0 {
            return Err("invalid trade notional".into());
        }
        let buy = match get(side_col)? {
            "buy" | "Buy" => true,
            "sell" | "Sell" => false,
            _ => return Err("invalid aggressor side".into()),
        };
        let fingerprint = (time, price.to_bits(), quantity.to_bits(), buy);
        if let Some(previous) = ids.get(id) {
            if *previous != fingerprint {
                return Err("conflicting duplicate trade ID".into());
            }
            continue;
        }
        if ids.len() >= MAX_HOUR_IDS {
            return Err("hourly trade ID limit".into());
        }
        // Numeric exchange IDs also protect against duplicates across hour boundaries.
        // Bybit perpetual IDs are UUIDs and are deduplicated within their event hour.
        if spec.venue == 2 || spec.spot {
            let next = id.parse::<u64>().map_err(|_| "invalid numeric trade ID")?;
            if numeric_id.is_some_and(|previous| next <= previous) {
                return Err("trade IDs regress".into());
            }
            numeric_id = Some(next);
        }
        ids.insert(id.to_owned(), fingerprint);
        let summary = hours.entry(hour).or_insert_with(|| FileSummary {
            validation: Default::default(),
            version: CACHE_VERSION,
            hour,
            source,
            unit,
            minutes: BTreeMap::new(),
            observations: 0,
            provider: if spec.venue == 1 {
                Provider::BybitArchive
            } else {
                Provider::OkxArchive
            },
        });
        let minute = summary.minutes.entry(time / MINUTE * MINUTE).or_default();
        minute.trade_count = Some(minute.trade_count.unwrap_or(0) + 1);
        minute.volume += notional;
        minute.delta += if buy { notional } else { -notional };
        if !minute.volume.is_finite() || !minute.delta.is_finite() {
            return Err("trade totals overflow".into());
        }
        let range = minute.price_range.get_or_insert([price, price]);
        range[0] = range[0].min(price);
        range[1] = range[1].max(price);
        archive::newest(&mut minute.price, Timed { time, value: price });
        summary.observations += 1;
    }
    // A valid but empty day/hour is not evidence of collection continuity. Leave it to fallback.
    Ok(hours)
}
