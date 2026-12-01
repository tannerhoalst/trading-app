//! Recover a historical Hyperliquid candle from finalized HyperCore fills.
//! No chart or live journal is modified. A bucket is admitted atomically.
use super::*;
use serde_json::{json, Value};
use std::collections::HashSet;

const PORTAL: &str = "https://portal.sqd.dev/datasets/hyperliquid-fills";
const INFO: &str = "https://api.hyperliquid.xyz/info";
const PAGE_BLOCKS: u64 = 5_000;
const FIVE: u64 = 5 * MINUTE;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Receipt {
    pub start_ms: u64,
    end_ms: u64,
    coin: String,
    first_block: u64,
    through_block: u64,
    stream_sha256: String,
    candle: VenueCandle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    price_check: Option<PriceCheck>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PriceCheck {
    fill_ohlc: [f64; 4],
    capture_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    venue_executions: Vec<Witness>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Execution {
    block: u64,
    tid: u64,
    time: u64,
    px: f64,
    sz: f64,
    buy: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Witness {
    trade: Execution,
    user: String,
    crossed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct VenueCandle {
    t: u64,
    #[serde(rename = "T")]
    end: u64,
    s: String,
    i: String,
    n: u64,
    o: String,
    h: String,
    l: String,
    c: String,
    v: String,
}

#[derive(Clone, Copy, Deserialize)]
struct Header {
    number: u64,
    timestamp: u64,
}
impl Header {
    fn check(self, expected: u64, last: u64, previous: Option<u64>, start_ms: u64) -> Result<()> {
        if self.number != expected
            || self.number > last
            || previous.map_or(self.timestamp >= start_ms, |prior| self.timestamp < prior)
        {
            return Err("non-contiguous finalized block range".into());
        }
        Ok(())
    }
}
#[derive(Deserialize)]
struct Block {
    header: Header,
    #[serde(default)]
    fills: Vec<Fill>,
}
#[derive(Deserialize)]
struct Fill {
    coin: String,
    time: u64,
    tid: u64,
    crossed: bool,
    side: String,
    px: f64,
    sz: f64,
}

struct Bucket<'a> {
    candle: &'a VenueCandle,
    minutes: BTreeMap<u64, Minute>,
    seen: HashSet<u64>,
    ohlc: Option<[f64; 4]>,
    base_volume: f64,
    first_ms: Option<u64>,
    first_prices: HashSet<u64>,
    extremes: [Option<Execution>; 2],
}

impl<'a> Bucket<'a> {
    fn new(candle: &'a VenueCandle) -> Self {
        Self {
            candle,
            minutes: BTreeMap::new(),
            seen: HashSet::new(),
            ohlc: None,
            base_volume: 0.0,
            first_ms: None,
            first_prices: HashSet::new(),
            extremes: [None, None],
        }
    }
    fn add_block(&mut self, block: Block) -> Result<()> {
        if !(self.candle.t..=self.candle.end).contains(&block.header.timestamp) {
            return Ok(());
        }
        // Each match has two account fills with the same execution ID. Verify
        // both sides while retaining the taker order supplied by the feed.
        let mut pairs = HashMap::new();
        for fill in block.fills {
            if fill.coin != self.candle.s || fill.time != block.header.timestamp {
                return Err("fill identity or block time mismatch".into());
            }
            let buy = match fill.side.as_str() {
                "B" => true,
                "A" => false,
                _ => return Err("unknown fill side".into()),
            };
            let identity = (fill.px.to_bits(), fill.sz.to_bits(), buy == fill.crossed);
            let (expected, sides) = pairs.entry(fill.tid).or_insert((identity, 0));
            let side = if fill.crossed { 1 } else { 2 };
            if *expected != identity || *sides & side != 0 {
                return Err("conflicting maker and taker executions".into());
            }
            *sides |= side;
            if fill.crossed {
                self.add(block.header.number, fill)?;
            }
        }
        if pairs.values().any(|(_, sides)| *sides != 3) {
            return Err("unpaired execution in finalized block".into());
        }
        Ok(())
    }
    fn add(&mut self, block: u64, fill: Fill) -> Result<()> {
        let quote = fill.px * fill.sz;
        if !quote.is_finite() || fill.px <= 0.0 || fill.sz <= 0.0 || !self.seen.insert(fill.tid) {
            return Err("invalid or duplicate taker execution".into());
        }
        let signed = if fill.side == "B" { quote } else { -quote };
        if *self.first_ms.get_or_insert(fill.time) == fill.time {
            self.first_prices.insert(fill.px.to_bits());
        }
        let bar = self.ohlc.get_or_insert([fill.px; 4]);
        for (i, new_extreme) in [fill.px < bar[2], fill.px > bar[1]].into_iter().enumerate() {
            if self.extremes[i].is_none() || new_extreme {
                self.extremes[i] = Some(Execution {
                    block,
                    tid: fill.tid,
                    time: fill.time,
                    px: fill.px,
                    sz: fill.sz,
                    buy: fill.side == "B",
                });
            }
        }
        bar[1] = bar[1].max(fill.px);
        bar[2] = bar[2].min(fill.px);
        bar[3] = fill.px;
        self.base_volume += fill.sz;
        let m = self.minutes.entry(fill.time / MINUTE * MINUTE).or_default();
        *m.trade_count.get_or_insert(0) += 1;
        m.volume += quote;
        m.delta += signed;
        let range = m.price_range.get_or_insert([fill.px; 2]);
        range[0] = range[0].min(fill.px);
        range[1] = range[1].max(fill.px);
        m.price = Some(Timed {
            time: fill.time,
            value: fill.px,
        });
        Ok(())
    }
    fn checked(&self, capture: &FileSummary, witnesses: &[Witness]) -> Result<Option<PriceCheck>> {
        let c = self.candle;
        let qty = c.v.parse::<f64>().map_err(|_| "invalid candle volume")?;
        if !qty.is_finite()
            || qty < 0.0
            || self.seen.len() as u64 != c.n
            || (self.base_volume - qty).abs() > 1e-10 * qty.max(1.0)
        {
            return Err(format!(
                "finalized fills disagree with venue totals: {} of {} trades, {} of {} base",
                self.seen.len(),
                c.n,
                self.base_volume,
                qty
            ));
        }
        let Some(prices) = self.ohlc else {
            return Ok(None);
        };
        let mut reference = [0.0; 4];
        for (dst, text) in reference.iter_mut().zip([&c.o, &c.h, &c.l, &c.c]) {
            *dst = text
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or("invalid venue candle price")?;
        }
        let [open, high, low, close] = reference;
        if low > high || !(low..=high).contains(&open) || !(low..=high).contains(&close) {
            return Err("invalid venue candle price range".into());
        }
        if prices == reference {
            return Ok(None);
        }
        // A venue candle can omit an intrablock extreme that actually traded.
        // A wider fill range needs the same observed extreme in the independent
        // trade capture, in the same minute. A narrower range cannot qualify.
        let captured = |t: &u64| {
            capture.minutes.get(t).filter(|m| {
                m.finalized_fills.is_none()
                    && matches!(
                        capture.provider,
                        Provider::HyperliquidCheckedArchive | Provider::CryptoHftData
                    )
            })
        };
        let range_verified = |i: usize, px: f64| {
            witnesses
                .iter()
                .any(|w| Some(&w.trade) == self.extremes[i].as_ref())
                || self.minutes.iter().any(|(t, m)| {
                    m.price_range.is_some_and(|r| r[i] == px)
                        && captured(t)
                            .and_then(|m| m.price_range)
                            .is_some_and(|r| r[i] == px)
                })
        };
        let (&last_minute, last) = self
            .minutes
            .last_key_value()
            .ok_or("missing last execution")?;
        let last = last.price.ok_or("missing closing price")?;
        let close_verified = captured(&last_minute)
            .and_then(|m| m.price)
            .is_some_and(|p| p.time == last.time && p.value == last.value);
        let verified = self.first_prices.contains(&reference[0].to_bits())
            && (prices[1] == reference[1]
                || (prices[1] > reference[1] && range_verified(1, prices[1])))
            && (prices[2] == reference[2]
                || (prices[2] < reference[2] && range_verified(0, prices[2])))
            && (prices[3] == reference[3] || close_verified);
        if !verified {
            return Err(format!(
                "uncorroborated execution prices {prices:?}, venue {reference:?}"
            ));
        }
        Ok(Some(PriceCheck {
            fill_ohlc: prices,
            capture_sha256: capture.fingerprint()?,
            venue_executions: witnesses.to_vec(),
        }))
    }

    async fn verify(
        &self,
        client: &reqwest::Client,
        capture: &FileSummary,
    ) -> Result<Option<PriceCheck>> {
        let initial = self.checked(capture, &[]);
        if initial.is_ok() {
            return initial;
        }
        let mut witnesses = Vec::new();
        for (index, text) in [&self.candle.l, &self.candle.h].into_iter().enumerate() {
            let Some(trade) = &self.extremes[index] else {
                continue;
            };
            let Some(reference) = text.parse::<f64>().ok() else {
                continue;
            };
            if (index == 0 && trade.px < reference) || (index == 1 && trade.px > reference) {
                if let Some(witness) = trade.confirm(client, &self.candle.s).await? {
                    witnesses.push(witness);
                }
            }
        }
        self.checked(capture, &witnesses)
    }
}

impl Execution {
    // Look up the two public participants only when a disputed extreme needs
    // venue evidence. Verify the individual match against the venue account API.
    async fn confirm(&self, client: &reqwest::Client, coin: &str) -> Result<Option<Witness>> {
        let q = json!({"type":"hyperliquidFills","fromBlock":self.block,"toBlock":self.block,
            "fields":{"block":{"number":true},"fill":{"tid":true,"user":true,"crossed":true}},
            "fills":[{"coin":[coin]}]});
        let data = bytes(
            client.post(format!("{PORTAL}/finalized-stream")).json(&q),
            8 << 20,
        )
        .await?;
        let block: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        if block["header"]["number"].as_u64() != Some(self.block) {
            return Err("wrong finalized block for price verification".into());
        }
        let fills = block["fills"]
            .as_array()
            .ok_or("missing accounts for disputed execution")?;
        for fill in fills.iter().filter(|f| f["tid"].as_u64() == Some(self.tid)) {
            let user = fill["user"].as_str().ok_or("missing fill account")?;
            let crossed = fill["crossed"].as_bool().ok_or("missing fill role")?;
            let q = json!({"type":"userFillsByTime","user":user,"startTime":self.time,
                "endTime":self.time + 1,"aggregateByTime":false});
            let data = bytes(client.post(INFO).json(&q), 4 << 20).await?;
            let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            if rows
                .iter()
                .any(|row| self.matches_account(row, coin, crossed))
            {
                return Ok(Some(Witness {
                    trade: self.clone(),
                    user: user.to_owned(),
                    crossed,
                }));
            }
        }
        Ok(None)
    }

    fn matches_account(&self, row: &Value, coin: &str, crossed: bool) -> bool {
        row["coin"].as_str() == Some(coin)
            && row["tid"].as_u64() == Some(self.tid)
            && row["time"].as_u64() == Some(self.time)
            && row["px"].as_str().and_then(|v| v.parse().ok()) == Some(self.px)
            && row["sz"].as_str().and_then(|v| v.parse().ok()) == Some(self.sz)
            && row["crossed"].as_bool() == Some(crossed)
            && row["side"].as_str() == Some(if self.buy == crossed { "B" } else { "A" })
    }
}

// The public Portal may temporarily have no worker for an old range. Honor its
// retry window and keep the gap visible if the bounded retry budget runs out.
async fn bytes(req: reqwest::RequestBuilder, limit: usize) -> Result<Vec<u8>> {
    for attempt in 0..6 {
        let response = req
            .try_clone()
            .ok_or("unrepeatable request")?
            .header("User-Agent", "trading-app/0.2 (historical research)")
            .send()
            .await;
        let mut response = match response {
            Ok(r) if r.status().is_success() => r,
            Ok(r)
                if attempt < 5 && (r.status().as_u16() == 429 || r.status().is_server_error()) =>
            {
                let delay = r
                    .headers()
                    .get("retry-after")
                    .and_then(|s| s.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(1 << attempt);
                if delay > 60 {
                    return Err(format!("historical source deferred for {delay}s"));
                }
                tokio::time::sleep(Duration::from_secs(delay.max(1))).await;
                continue;
            }
            Ok(r) => return Err(format!("historical source HTTP {}", r.status())),
            Err(_) if attempt < 2 => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut buf = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            if buf.len() + chunk.len() > limit {
                return Err("historical response exceeds size limit".into());
            }
            buf.extend_from_slice(&chunk);
        }
        return Ok(buf);
    }
    Err("historical source retry budget exhausted".into())
}

// The venue explorer supplies a time index. Portal headers also work when
// the explorer has exhausted its older-block allowance.
async fn header_time(client: &reqwest::Client, number: u64) -> Result<u64> {
    let request = client
        .post("https://rpc.hyperliquid.xyz/explorer")
        .json(&json!({"type":"blockDetails","height":number}));
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Details {
        height: u64,
        block_time: u64,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        block_details: Details,
    }
    if let Ok(data) = bytes(request, 16 << 20).await {
        if let Ok(reply) = serde_json::from_slice::<Reply>(&data) {
            if reply.block_details.height == number {
                return Ok(reply.block_details.block_time);
            }
        }
    }
    let q = json!({"type":"hyperliquidFills","fromBlock":number,"toBlock":number,"includeAllBlocks":true,
        "fields":{"block":{"number":true,"timestamp":true}}});
    let data = bytes(
        client.post(format!("{PORTAL}/finalized-stream")).json(&q),
        4096,
    )
    .await?;
    let block: Block = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if block.header.number != number {
        return Err("wrong block in timestamp index".into());
    }
    Ok(block.header.timestamp)
}

#[derive(Default)]
pub(super) struct History {
    anchor: Option<Header>,
    spot: Option<String>,
}

impl History {
    async fn coin(
        &mut self,
        client: &reqwest::Client,
        instrument: Instrument,
        spot: bool,
    ) -> Result<String> {
        if !spot {
            return Ok(instrument.base().into());
        }
        if self.spot.is_none() {
            let data = bytes(client.post(INFO).json(&json!({"type":"spotMeta"})), 4 << 20).await?;
            let meta: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            self.spot = crate::exchanges::hyperliquid::hyperliquid_spot_coin(instrument, &meta);
        }
        self.spot
            .clone()
            .ok_or("unresolved Hyperliquid spot pair".into())
    }

    // Interpolation is only a locator. Read an actual header before the start,
    // then prove both boundaries by traversing consecutive finalized blocks.
    async fn before(&mut self, client: &reqwest::Client, start: u64) -> Result<u64> {
        if self.anchor.is_none() {
            let data = bytes(client.get(format!("{PORTAL}/finalized-head")), 4096).await?;
            let head: Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let number = head["number"].as_u64().ok_or("invalid finalized head")?;
            self.anchor = Some(Header {
                number,
                timestamp: header_time(client, number).await?,
            });
        }
        let mut anchor = self.anchor.unwrap();
        let target = start.saturating_sub(20_000);
        let mut period = 72.0;
        for _ in 0..15 {
            let estimate =
                anchor.number as f64 + (target as f64 - anchor.timestamp as f64) / period;
            if estimate < 0.0 {
                return Err("date outside HyperCore history".into());
            }
            let number = estimate as u64;
            let stamp = header_time(client, number).await?;
            if stamp < start && start - stamp <= 90_000 {
                return Ok(number);
            }
            if number != anchor.number {
                period = ((stamp as f64 - anchor.timestamp as f64)
                    / (number as f64 - anchor.number as f64))
                    .clamp(25.0, 500.0);
            }
            anchor = Header {
                number,
                timestamp: stamp,
            };
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Err("could not bracket historical block time".into())
    }

    async fn bucket(
        &mut self,
        client: &reqwest::Client,
        c: &VenueCandle,
        capture: &FileSummary,
    ) -> Result<(BTreeMap<u64, Minute>, Receipt)> {
        let first = self.before(client, c.t).await?;
        let mut number = first;
        let mut previous_time = None;
        let mut bucket = Bucket::new(c);
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        // Includes the two bounding headers, even for a completely quiet market.
        while number - first < 200_000 {
            let last = number + PAGE_BLOCKS - 1;
            let q = json!({"type":"hyperliquidFills","fromBlock":number,"toBlock":last,"includeAllBlocks":true,
                "fields":{"block":{"number":true,"timestamp":true},"fill":{"coin":true,"time":true,"tid":true,"px":true,"sz":true,"side":true,"crossed":true}},
                "fills":[{"coin":[c.s]}]});
            let data = bytes(
                client.post(format!("{PORTAL}/finalized-stream")).json(&q),
                32 << 20,
            )
            .await?;
            let page_start = number;
            for line in data.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                let block: Block = serde_json::from_slice(line).map_err(|e| e.to_string())?;
                let h = block.header;
                h.check(number, last, previous_time, c.t)?;
                digest.update(line);
                digest.update(b"\n");
                if h.timestamp > c.end {
                    let price_check = bucket.verify(client, capture).await?;
                    self.anchor = Some(h);
                    return Ok((
                        bucket.minutes,
                        Receipt {
                            start_ms: c.t,
                            end_ms: c.end + 1,
                            coin: c.s.clone(),
                            first_block: first,
                            through_block: number,
                            stream_sha256: digest
                                .finish()
                                .as_ref()
                                .iter()
                                .map(|b| format!("{b:02x}"))
                                .collect(),
                            candle: c.clone(),
                            price_check,
                        },
                    ));
                }
                bucket.add_block(block)?;
                number += 1;
                previous_time = Some(h.timestamp);
            }
            if page_start == number {
                return Err("empty finalized block range".into());
            }
        }
        Err("historical block budget exceeded".into())
    }

    pub(super) async fn repair(
        &mut self,
        client: &reqwest::Client,
        instrument: Instrument,
        file: &mut FileSummary,
    ) -> Result<()> {
        let coin = self
            .coin(client, instrument, sources()[file.source].spot)
            .await?;
        let hour = file.hour;
        for (interval, width) in [("5m", FIVE), ("1h", HOUR)] {
            let missing: BTreeSet<_> = (hour..hour + HOUR)
                .step_by(MINUTE as usize)
                .filter(|&t| !super::study::observed_trade(file, t))
                .map(|t| t / width * width)
                .collect();
            if missing.is_empty() {
                return Ok(());
            }
            let request = json!({"type":"candleSnapshot","req":{
                "coin":coin,"interval":interval,"startTime":hour,"endTime":hour+HOUR-1
            }});
            let data = bytes(client.post(INFO).json(&request), 1 << 20).await?;
            let candles: Vec<VenueCandle> =
                serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            let mut handled = BTreeSet::new();
            for c in &candles {
                if c.s != coin
                    || c.i != interval
                    || c.t % width != 0
                    || !(hour..hour + HOUR).contains(&c.t)
                    || c.end.checked_sub(c.t) != Some(width - 1)
                    || !handled.insert(c.t)
                {
                    return Err("invalid reference candle identity".into());
                }
            }
            let mut errors = Vec::new();
            for c in &candles {
                if missing.contains(&c.t) {
                    let (mut minutes, receipt) = match self.bucket(client, c, file).await {
                        Ok(bucket) => bucket,
                        Err(e) => {
                            errors.push(format!("{} {interval} {}: {e}", c.s, c.t));
                            continue;
                        }
                    };
                    let groups: BTreeSet<_> = (c.t..=c.end)
                        .step_by(MINUTE as usize)
                        .filter(|&t| !super::study::observed_trade(file, t))
                        .map(|t| t / FIVE)
                        .collect();
                    for t in (c.t..=c.end).step_by(MINUTE as usize) {
                        if !groups.contains(&(t / FIVE)) {
                            continue;
                        }
                        let mut m = minutes.remove(&t).unwrap_or_default();
                        m.trade_count.get_or_insert(0);
                        m.finalized_fills = Some(Box::new(receipt.clone()));
                        file.minutes.insert(t, m);
                    }
                    file.observations = file
                        .minutes
                        .values()
                        .map(|m| m.trade_count.unwrap_or(0) as usize)
                        .sum();
                }
            }
            if !errors.is_empty() {
                return Err(errors.join(" | "));
            }
        }
        if (hour..hour + HOUR)
            .step_by(MINUTE as usize)
            .any(|t| !super::study::observed_trade(file, t))
        {
            Err("no venue candle covers remaining trade gaps".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle() -> VenueCandle {
        VenueCandle {
            t: 0,
            end: FIVE - 1,
            s: "BTC".into(),
            i: "5m".into(),
            n: 2,
            o: "100".into(),
            h: "110".into(),
            l: "100".into(),
            c: "110".into(),
            v: "3".into(),
        }
    }

    fn capture() -> FileSummary {
        FileSummary {
            version: CACHE_VERSION,
            hour: 0,
            source: 15,
            unit: 1.0,
            minutes: Default::default(),
            observations: 0,
            provider: Provider::HyperliquidCheckedArchive,
            validation: Default::default(),
        }
    }

    fn trade(id: u64, time: u64, price: f64, size: f64, buy: bool) -> Block {
        let fills = [false, true]
            .into_iter()
            .map(|crossed| Fill {
                coin: "BTC".into(),
                time,
                tid: id,
                crossed,
                side: if buy == crossed { "B" } else { "A" }.into(),
                px: price,
                sz: size,
            })
            .collect();
        Block {
            header: Header {
                number: id,
                timestamp: time,
            },
            fills,
        }
    }

    fn two_trades(c: &VenueCandle) -> Bucket<'_> {
        let mut bucket = Bucket::new(c);
        bucket.add_block(trade(4, 50, 100.0, 2.0, true)).unwrap();
        bucket
            .add_block(trade(8, MINUTE, 110.0, 1.0, false))
            .unwrap();
        bucket
    }

    #[test]
    fn counts_each_match_once_and_owns_trades_by_exchange_minute() {
        let c = candle();
        let mut b = two_trades(&c);
        b.add_block(trade(11, FIVE, 5.0, 5.0, true)).unwrap();
        assert!(b.checked(&capture(), &[]).unwrap().is_none());
        assert_eq!(b.minutes.len(), 2);
        assert_eq!(b.minutes[&0].delta, 200.0);
        assert_eq!(b.minutes[&MINUTE].delta, -110.0);
        assert_eq!(b.minutes[&MINUTE].volume, 110.0);
        assert_eq!(b.minutes[&MINUTE].trade_count, Some(1));
    }

    #[test]
    fn rejects_missing_conflicting_and_repeated_execution_sides() {
        let c = candle();
        for invalid in ["unpaired", "side", "size", "duplicate", "clock", "market"] {
            let mut block = trade(4, 50, 100.0, 2.0, true);
            match invalid {
                "unpaired" => {
                    block.fills.pop();
                }
                "side" => block.fills[0].side = "B".into(),
                "size" => block.fills[0].sz = 9.0,
                "duplicate" => block.fills[0].crossed = true,
                "clock" => block.fills[0].time += 1,
                _ => block.fills[0].coin = "ETH".into(),
            }
            assert!(Bucket::new(&c).add_block(block).is_err(), "{invalid}");
        }
        assert!(two_trades(&c)
            .add_block(trade(4, MINUTE + 2, 100.0, 2.0, true))
            .is_err());
    }

    #[test]
    fn requires_independent_counts_size_and_prices() {
        for change in ["count", "volume", "high", "open", "close"] {
            let mut c = candle();
            match change {
                "count" => c.n += 1,
                "volume" => c.v = "3.1".into(),
                "high" => c.h = "109".into(),
                "open" => c.o = "99".into(),
                _ => c.c = "109".into(),
            }
            assert!(two_trades(&c).checked(&capture(), &[]).is_err(), "{change}");
        }
        let mut c = candle();
        c.h = "112".into();
        c.n = 3;
        c.v = "4".into();
        let mut archive = capture();
        let mut b = Bucket::new(&c);
        b.add_block(trade(4, 50, 100.0, 2.0, true)).unwrap();
        b.add_block(trade(5, MINUTE, 115.0, 1.0, true)).unwrap();
        b.add_block(trade(8, MINUTE + 1, 110.0, 1.0, false))
            .unwrap();
        archive.minutes.insert(MINUTE, b.minutes[&MINUTE].clone());
        let proof = b.checked(&archive, &[]).unwrap().unwrap();
        assert_eq!(proof.fill_ohlc, [100.0, 115.0, 100.0, 110.0]);
        assert_eq!(proof.capture_sha256, archive.fingerprint().unwrap());
        let wrong_minute = archive.minutes.remove(&MINUTE).unwrap();
        archive.minutes.insert(0, wrong_minute);
        assert!(b.checked(&archive, &[]).is_err());
    }

    #[test]
    fn only_an_exact_exchange_account_fill_can_certify_a_disputed_extreme() {
        let mut c = candle();
        c.h = "112".into();
        c.n = 3;
        c.v = "4".into();
        let mut b = Bucket::new(&c);
        b.add_block(trade(4, 50, 100.0, 2.0, true)).unwrap();
        b.add_block(trade(5, MINUTE, 115.0, 1.0, true)).unwrap();
        b.add_block(trade(8, MINUTE + 1, 110.0, 1.0, false))
            .unwrap();
        let execution = b.extremes[1].clone().unwrap();
        let mut row = json!({"tid":5,"coin":"BTC","time":MINUTE,"px":"115","sz":"1","side":"B","crossed":true});
        assert!(execution.matches_account(&row, "BTC", true));
        for (key, value) in [
            ("tid", json!(6)),
            ("coin", json!("ETH")),
            ("time", json!(1)),
            ("px", json!("114")),
            ("sz", json!("2")),
            ("side", json!("A")),
            ("crossed", json!(false)),
        ] {
            let mut other = row.clone();
            other[key] = value;
            assert!(!execution.matches_account(&other, "BTC", true), "{key}");
        }
        row["side"] = json!("A");
        row["crossed"] = json!(false);
        assert!(execution.matches_account(&row, "BTC", false));
        let mut witness = Witness {
            trade: execution,
            user: "public participant".into(),
            crossed: false,
        };
        assert!(b
            .checked(&capture(), std::slice::from_ref(&witness))
            .unwrap()
            .is_some());
        witness.trade.tid += 1;
        assert!(b.checked(&capture(), &[witness]).is_err());
    }

    #[test]
    fn missing_rows_do_not_establish_a_quiet_market() {
        let mut c = candle();
        assert!(Bucket::new(&c).checked(&capture(), &[]).is_err());
        c.n = 0;
        c.v = "0".into();
        assert!(Bucket::new(&c).checked(&capture(), &[]).is_ok());
        let mut partial = capture();
        partial.provider = Provider::SqdFinalizedFills;
        partial.minutes.insert(
            0,
            Minute {
                trade_count: Some(0),
                ..Default::default()
            },
        );
        assert!(!study::observed_trade(&partial, 0));
        assert!(!study::observed_trade(&partial, MINUTE));
        partial.minutes.get_mut(&0).unwrap().finalized_fills = Some(Box::new(Receipt {
            start_ms: 0,
            end_ms: FIVE,
            coin: c.s.clone(),
            first_block: 10,
            through_block: 12,
            stream_sha256: "proof".into(),
            candle: c,
            price_check: None,
        }));
        assert!(study::observed_trade(&partial, 0));
        assert!(!study::observed_trade(&partial, MINUTE));
    }

    #[test]
    fn detects_missing_initial_boundary_block_gaps_and_clock_regression() {
        let h = Header {
            number: 10,
            timestamp: 100,
        };
        assert!(h.check(10, 20, None, 101).is_ok());
        assert!(h.check(10, 20, None, 100).is_err());
        assert!(h.check(9, 20, Some(99), 0).is_err());
        assert!(h.check(10, 9, Some(99), 0).is_err());
        assert!(h.check(10, 20, Some(101), 0).is_err());
        assert!(h.check(10, 20, Some(100), 0).is_ok());
    }
}
