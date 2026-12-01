//! One atomic exchange message per transition. Prices/quantities never use float map keys.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

pub const SCHEMA: u32 = 1;
pub const SCALE: i64 = 100_000_000;
pub const STALE_MS: u64 = 2_000;
pub const RETENTION_MS: u64 = 14 * 86_400_000;
pub type Result<T> = std::result::Result<T, String>;
pub type Level = (i64, i64);

pub fn decimal(s: &str) -> Result<i64> {
    let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || !fraction.bytes().all(|c| c.is_ascii_digit())
        || (fraction.len() > 8 && fraction[8..].bytes().any(|c| c != b'0'))
    {
        return Err(format!("unsupported nonnegative decimal: {s}"));
    }
    let fraction = &fraction[..fraction.len().min(8)];
    whole
        .parse::<i64>()
        .ok()
        .and_then(|w| w.checked_mul(SCALE))
        .and_then(|w| {
            w.checked_add(
                fraction.parse::<i64>().unwrap_or(0) * 10i64.pow(8 - fraction.len() as u32),
            )
        })
        .ok_or_else(|| "decimal overflow".into())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Snapshot {
        id: u64,
        bids: Vec<Level>,
        asks: Vec<Level>,
    },
    Update {
        first: u64,
        last: u64,
        previous: u64,
        bids: Vec<Level>,
        asks: Vec<Level>,
    },
    Gap {
        reason: String,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Input {
    pub received_ns: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usable_after_ns: Option<u64>,
    pub exchange_ms: u64,
    pub transaction_ms: Option<u64>,
    pub event: Event,
}
impl Input {
    pub fn time(&self) -> u64 {
        self.received_ns.max(self.usable_after_ns.unwrap_or(0)) / 1_000_000
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Minute {
    pub time: u64,
    pub obi_integral: [f64; 4],
    pub coverage_ms: [u64; 4],
    pub depth_integral: f64,
    pub ofi: f64,
    pub events: u64,
    pub resets: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bar {
    pub time: u64,
    pub obi: [Option<f64>; 4],
    pub ofi: Option<f64>,
    pub normalized_ofi: Option<f64>,
    pub coverage: [f64; 4],
    pub complete: bool,
    pub provisional: bool,
    pub events: u64,
    pub resets: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Window {
    pub milliseconds: u64,
    pub ofi: Option<f64>,
    pub normalized_ofi: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Features {
    pub schema: u32,
    pub last_update_id: Option<String>,
    pub input_received_ms: u64,
    pub exchange_ms: u64,
    pub synchronized: bool,
    pub reason: String,
    pub spread: Option<f64>,
    pub obi: [Option<f64>; 4],
    pub bid_depth: [Option<f64>; 4],
    pub ask_depth: [Option<f64>; 4],
    pub windows: Vec<Window>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Observation {
    time: u64,
    ofi: f64,
    depth: f64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Engine {
    bids: BTreeMap<i64, i64>,
    asks: BTreeMap<i64, i64>,
    bounds: Option<(i64, i64)>,
    id: Option<u64>,
    bridged: bool,
    pub synchronized: bool,
    pub reason: String,
    last_ms: u64,
    exchange_ms: u64,
    integrated_ms: u64,
    since_ms: u64,
    observations: VecDeque<Observation>,
    pub minutes: BTreeMap<u64, Minute>,
    pub duplicates: u64,
    pub gaps: u64,
}
impl Engine {
    fn top(&self) -> Option<(Level, Level)> {
        let (&bp, &bq) = self.bids.last_key_value()?;
        let (&ap, &aq) = self.asks.first_key_value()?;
        let (floor, ceiling) = self.bounds?;
        (bp < ap && bp >= floor && ap <= ceiling).then_some(((bp, bq), (ap, aq)))
    }
    fn depths(&self) -> [(Option<f64>, Option<f64>); 4] {
        let mut out = [(None, None); 4];
        let Some(((bp, bq), (ap, aq))) = self.top() else {
            return out;
        };
        out[0] = (
            Some(bq as f64 / SCALE as f64),
            Some(aq as f64 / SCALE as f64),
        );
        let (floor, ceiling) = self.bounds.unwrap();
        let twice_midpoint = i128::from(bp) + i128::from(ap);
        for (i, bps) in [1, 5, 10].iter().enumerate() {
            let lo = ((twice_midpoint * (10_000 - bps) + 19_999) / 20_000) as i64;
            let hi = (twice_midpoint * (10_000 + bps) / 20_000) as i64;
            if lo >= floor && hi <= ceiling {
                let bid: i128 = self.bids.range(lo..).map(|(_, q)| i128::from(*q)).sum();
                let ask: i128 = self.asks.range(..=hi).map(|(_, q)| i128::from(*q)).sum();
                out[i + 1] = (
                    Some(bid as f64 / SCALE as f64),
                    Some(ask as f64 / SCALE as f64),
                );
            }
        }
        out
    }
    fn values(&self) -> ([Option<f64>; 4], f64) {
        let depths = self.depths();
        let mut obi = [None; 4];
        for (i, (b, a)) in depths.iter().enumerate() {
            if let (Some(b), Some(a)) = (b, a) {
                if b + a > 0.0 {
                    obi[i] = Some(100.0 * (b - a) / (b + a));
                }
            }
        }
        (
            obi,
            (depths[0].0.unwrap_or(0.0) + depths[0].1.unwrap_or(0.0)) / 2.0,
        )
    }
    pub fn advance(&mut self, now: u64) {
        if self.synchronized
            && self.last_ms >= self.exchange_ms
            && self.last_ms - self.exchange_ms <= STALE_MS
        {
            let end = now
                .min(self.last_ms.saturating_add(STALE_MS))
                .min(self.exchange_ms.saturating_add(STALE_MS));
            let (obi, depth) = self.values();
            let mut start = self.integrated_ms;
            while start < end {
                let time = start / 60_000 * 60_000;
                let stop = end.min(time + 60_000);
                let row = self.minutes.entry(time).or_insert_with(|| Minute {
                    time,
                    ..Minute::default()
                });
                for (i, value) in obi.iter().enumerate() {
                    if let Some(v) = value {
                        row.obi_integral[i] += v * (stop - start) as f64;
                        row.coverage_ms[i] += stop - start;
                    }
                }
                row.depth_integral += depth * (stop - start) as f64;
                start = stop;
            }
        }
        self.integrated_ms = self.integrated_ms.max(now);
        let oldest = now.saturating_sub(RETENTION_MS) / 60_000 * 60_000;
        while self
            .minutes
            .first_key_value()
            .is_some_and(|(&time, _)| time < oldest)
        {
            self.minutes.pop_first();
        }
    }
    fn invalidate(&mut self, time: u64, reason: &str) {
        self.synchronized = false;
        self.id = None;
        self.observations.clear();
        self.reason = reason.into();
        self.gaps += 1;
        let start = time / 60_000 * 60_000;
        self.minutes
            .entry(start)
            .or_insert_with(|| Minute {
                time: start,
                ..Minute::default()
            })
            .resets += 1;
    }
    pub fn apply(&mut self, input: &Input) -> Result<()> {
        let result = self.apply_inner(input);
        if let Err(reason) = &result {
            if self.id.is_some() {
                self.invalidate(input.time().max(self.last_ms), reason);
            }
        }
        result
    }
    fn apply_inner(&mut self, input: &Input) -> Result<()> {
        let now = input.time();
        if now < self.last_ms {
            self.invalidate(self.last_ms, "capture clock moved backwards");
            return Err(self.reason.clone());
        }
        // Duplicates and stale buffered updates must not accrue coverage or refresh freshness.
        if let Event::Update { last, .. } = input.event {
            if self.id.is_some_and(|id| last <= id) {
                self.duplicates += 1;
                return Ok(());
            }
        }
        self.advance(now);
        if let Event::Gap { reason } = &input.event {
            self.invalidate(now, reason);
            self.last_ms = now;
            return Ok(());
        }
        let prior = self.top();
        let mut ofi = None;
        match &input.event {
            Event::Snapshot { id, bids, asks } => {
                let mut b = BTreeMap::new();
                let mut a = BTreeMap::new();
                apply_levels(&mut b, bids)?;
                apply_levels(&mut a, asks)?;
                if self.synchronized && self.id == Some(*id) && self.bids == b && self.asks == a {
                    self.duplicates += 1;
                    return Ok(());
                }
                self.invalidate(now, "snapshot awaiting sequence bridge");
                self.bounds = b
                    .first_key_value()
                    .zip(a.last_key_value())
                    .map(|((b, _), (a, _))| (*b, *a));
                self.bids = b;
                self.asks = a;
                self.id = Some(*id);
                self.bridged = false;
                self.since_ms = now;
            }
            Event::Update {
                first,
                last,
                previous,
                bids,
                asks,
            } => {
                let Some(id) = self.id else { return Ok(()) };
                let connects = if self.bridged {
                    *previous == id
                } else {
                    (*first <= id && id <= *last) || *previous == id
                };
                if !connects || first > last {
                    self.invalidate(now, "exchange sequence gap");
                    return Err(self.reason.clone());
                }
                if self.bridged
                    && (now.saturating_sub(self.last_ms) > STALE_MS
                        || self.last_ms.abs_diff(self.exchange_ms) > STALE_MS
                        || now.abs_diff(input.exchange_ms) > STALE_MS)
                {
                    self.observations.clear();
                    self.since_ms = now;
                }
                // Parse/validate the entire atomic update before mutating either side.
                validate_levels(bids)?;
                validate_levels(asks)?;
                apply_levels(&mut self.bids, bids)?;
                apply_levels(&mut self.asks, asks)?;
                // Prices outside the certified snapshot interval cannot expand coverage.
                if let Some((lo, hi)) = self.bounds {
                    self.bids.retain(|p, _| *p >= lo && *p <= hi);
                    self.asks.retain(|p, _| *p >= lo && *p <= hi);
                }
                if self.bids.len() + self.asks.len() > 100_000 {
                    self.invalidate(now, "book capacity exceeded");
                    return Err(self.reason.clone());
                }
                let Some((bid, ask)) = self.top() else {
                    self.invalidate(now, "crossed, empty or exhausted book");
                    return Err(self.reason.clone());
                };
                if self.bridged {
                    if let Some((old_bid, old_ask)) = prior {
                        ofi = Some(cont(old_bid, old_ask, bid, ask));
                    }
                }
                self.id = Some(*last);
                self.bridged = true;
                self.synchronized = true;
                self.reason = "synchronized".into();
            }
            Event::Gap { .. } => unreachable!(),
        }
        self.last_ms = now;
        self.exchange_ms = input.exchange_ms;
        let (_, depth) = self.values();
        if self.synchronized {
            self.observations.push_back(Observation {
                time: now,
                ofi: ofi.unwrap_or(0.0),
                depth,
            });
            while self
                .observations
                .front()
                .is_some_and(|v| v.time < now.saturating_sub(31_000))
            {
                self.observations.pop_front();
            }
        }
        if let Some(ofi) = ofi {
            let time = now / 60_000 * 60_000;
            let row = self.minutes.entry(time).or_insert_with(|| Minute {
                time,
                ..Minute::default()
            });
            row.ofi += ofi;
            row.events += 1;
        }
        Ok(())
    }
    pub fn features(&self, now: u64) -> Features {
        let fresh = self.synchronized
            && now >= self.last_ms
            && now - self.last_ms <= STALE_MS
            && now >= self.exchange_ms
            && now - self.exchange_ms <= STALE_MS;
        let depths = self.depths();
        let windows = [1000, 5000, 30000]
            .iter()
            .map(|&width| {
                let start = now.saturating_sub(width);
                let eligible = fresh
                    && start >= self.since_ms
                    && self.observations.front().is_some_and(|v| v.time <= start);
                let ofi: f64 = self
                    .observations
                    .iter()
                    .filter(|v| v.time > start && v.time <= now)
                    .map(|v| v.ofi)
                    .sum();
                let mut integral = 0.0;
                for (i, o) in self.observations.iter().enumerate() {
                    let end = self
                        .observations
                        .get(i + 1)
                        .map_or(now, |n| n.time)
                        .min(now);
                    integral += o.depth * end.saturating_sub(o.time.max(start)) as f64;
                }
                let depth = integral / width as f64;
                Window {
                    milliseconds: width,
                    ofi: eligible.then_some(ofi),
                    normalized_ofi: (eligible && depth > 0.0).then_some(ofi / depth),
                }
            })
            .collect();
        Features {
            schema: SCHEMA,
            last_update_id: self.id.map(|id| id.to_string()),
            input_received_ms: self.last_ms,
            exchange_ms: self.exchange_ms,
            synchronized: fresh,
            reason: if fresh {
                self.reason.clone()
            } else if self.synchronized {
                "stale source".into()
            } else {
                self.reason.clone()
            },
            spread: fresh
                .then(|| self.top().map(|(b, a)| (a.0 - b.0) as f64 / SCALE as f64))
                .flatten(),
            obi: if fresh { self.values().0 } else { [None; 4] },
            bid_depth: std::array::from_fn(|i| if fresh { depths[i].0 } else { None }),
            ask_depth: std::array::from_fn(|i| if fresh { depths[i].1 } else { None }),
            windows,
        }
    }
}
fn validate_levels(levels: &[Level]) -> Result<()> {
    if levels.len() > 100_000 || levels.iter().any(|(p, q)| *p <= 0 || *q < 0) {
        return Err("invalid book level".into());
    }
    Ok(())
}
fn apply_levels(book: &mut BTreeMap<i64, i64>, levels: &[Level]) -> Result<()> {
    validate_levels(levels)?;
    for &(price, quantity) in levels {
        if quantity == 0 {
            book.remove(&price);
        } else {
            book.insert(price, quantity);
        }
    }
    Ok(())
}
pub fn cont(old_bid: Level, old_ask: Level, bid: Level, ask: Level) -> f64 {
    let value = if bid.0 >= old_bid.0 {
        i128::from(bid.1)
    } else {
        0
    } - if bid.0 <= old_bid.0 {
        i128::from(old_bid.1)
    } else {
        0
    } - if ask.0 <= old_ask.0 {
        i128::from(ask.1)
    } else {
        0
    } + if ask.0 >= old_ask.0 {
        i128::from(old_ask.1)
    } else {
        0
    };
    value as f64 / SCALE as f64
}
pub fn bars(minutes: &BTreeMap<u64, Minute>, interval: u64, now: u64, from: u64) -> Vec<Bar> {
    let mut groups: BTreeMap<u64, Minute> = BTreeMap::new();
    for row in minutes
        .values()
        .filter(|r| r.time + 60_000 > from && r.time <= now)
    {
        let time = row.time / interval * interval;
        let target = groups.entry(time).or_insert_with(|| Minute {
            time,
            ..Minute::default()
        });
        for i in 0..4 {
            target.obi_integral[i] += row.obi_integral[i];
            target.coverage_ms[i] += row.coverage_ms[i];
        }
        target.ofi += row.ofi;
        target.depth_integral += row.depth_integral;
        target.events += row.events;
        target.resets += row.resets;
    }
    groups
        .values()
        .map(|r| {
            let provisional = now < r.time + interval;
            let expected = now.min(r.time + interval).saturating_sub(r.time).max(1);
            let complete = r.coverage_ms[0] == expected && r.resets == 0;
            let usable = complete || (provisional && r.coverage_ms[0] > 0);
            let depth = r.depth_integral / r.coverage_ms[0].max(1) as f64;
            Bar {
                time: r.time,
                obi: std::array::from_fn(|i| {
                    ((r.coverage_ms[i] == expected || provisional) && r.coverage_ms[i] > 0)
                        .then(|| r.obi_integral[i] / r.coverage_ms[i] as f64)
                }),
                ofi: usable.then_some(r.ofi),
                normalized_ofi: (usable && depth > 0.0).then_some(r.ofi / depth),
                coverage: std::array::from_fn(|i| r.coverage_ms[i] as f64 / expected as f64),
                complete: complete && !provisional,
                provisional,
                events: r.events,
                resets: r.resets,
            }
        })
        .collect()
}

pub mod execution;
