//! Match captured fills to venue candle counts and recover late arrivals at file boundaries.
use super::*;
use serde_json::json;

#[derive(Deserialize)]
struct ExchangeCandle {
    t: u64,
    #[serde(rename = "T")]
    end: u64,
    s: String,
    i: String,
    n: u64,
}

#[derive(Default)]
pub(super) struct History {
    pub(super) study_day: Option<u64>,
    snapshot: Option<(Instrument, u64)>,
    counts: BTreeMap<(u64, u64), u64>,
    // The next iteration scans backwards, so today's primary is its adjacent file.
    recent: Option<(Instrument, u64, Bytes)>,
}

impl History {
    async fn refresh(
        &mut self,
        client: &reqwest::Client,
        pass: Option<&HistoryPass>,
        instrument: Instrument,
    ) -> Result<()> {
        let now = Utc::now().timestamp_millis() as u64;
        let end = self.study_day.map_or_else(
            || queue::end(now),
            |start| (start + 24 * HOUR).min(queue::end(now)),
        );
        if self.snapshot == Some((instrument, end)) {
            return Ok(());
        }
        let mut counts = BTreeMap::new();
        for (interval, span) in [
            ("1h", HOUR),
            ("15m", 15 * MINUTE),
            ("5m", 5 * MINUTE),
            ("1m", MINUTE),
        ] {
            if span == HOUR && self.study_day.is_none() {
                continue;
            }
            let start = self
                .study_day
                .unwrap_or_else(|| source_start(now, Kind::Trades))
                .max(queue::end(now).saturating_sub(4995 * span));
            if start >= end {
                continue;
            }
            let _slot = providers::admit(pass, Provider::CryptoHftData).await;
            let url = "https://api.hyperliquid.xyz/info";
            if providers::in_backoff(url) {
                return Err("Hyperliquid candle request deferred".into());
            }
            let response = client
                .post(url)
                .json(&json!({"type":"candleSnapshot","req":{
                    "coin":instrument.base(),"interval":interval,"startTime":start,"endTime":end-1
                }}))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if response.status().as_u16() == 429 {
                providers::defer(url, &response);
            }
            let rows: Vec<ExchangeCandle> = response
                .error_for_status()
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            if (self.study_day.is_none() && rows.is_empty()) || rows.len() > 5000 {
                return Err("invalid Hyperliquid candle window".into());
            }
            for row in rows {
                if row.s != instrument.base()
                    || row.i != interval
                    || row.t % span != 0
                    || row.end.checked_sub(row.t) != Some(span - 1)
                    || row.t < start
                    || row.t >= end
                    || counts.insert((span, row.t), row.n).is_some()
                {
                    return Err("invalid Hyperliquid candle identity or timestamp".into());
                }
            }
        }
        self.snapshot = Some((instrument, end));
        self.counts = counts;
        Ok(())
    }

    fn matched(&self, file: &FileSummary) -> u64 {
        let mut mask = 0;
        for span in [HOUR, 15 * MINUTE, 5 * MINUTE, MINUTE] {
            for start in (file.hour..file.hour + HOUR).step_by(span as usize) {
                let Some(&expected) = self.counts.get(&(span, start)) else {
                    continue;
                };
                let actual = file
                    .minutes
                    .range(start..start + span)
                    .try_fold(0u64, |s, (_, m)| s.checked_add(m.trade_count?));
                let bits = ((1u64 << (span / MINUTE)) - 1) << ((start - file.hour) / MINUTE);
                if actual == Some(expected) {
                    mask |= bits;
                } else {
                    mask &= !bits;
                }
            }
        }
        mask
    }

    /// A previously certified archive or a local trade journal may cover a gap in
    /// the current capture. Recheck the combined counts before accepting any minute.
    pub(super) fn restore_verified(
        &self,
        file: &mut FileSummary,
        other: &BTreeMap<u64, Minute>,
    ) -> usize {
        if !file.minutes.values().any(|m| m.incomplete_trades) {
            return 0;
        }
        let mut candidate = file.clone();
        let mut changed = 0u64;
        for (&time, _) in file.minutes.iter().filter(|(_, m)| m.incomplete_trades) {
            if let Some(replacement) = other
                .get(&time)
                .filter(|r| !r.incomplete_trades && r.trade_count.is_some())
            {
                candidate.minutes.insert(time, replacement.clone());
                changed |= 1 << ((time - file.hour) / MINUTE);
            }
        }
        if changed == 0 {
            return 0;
        }
        let mut matched = self.matched(&candidate);
        // Counts never span a quarter-hour boundary. Only commit a group if every
        // substituted minute that contributed to its evidence can also be committed.
        for i in (0..60).step_by(15) {
            let group = 0x7fff << i;
            if changed & group == 0 || changed & group & !matched != 0 {
                matched &= !group;
            }
        }
        let mut repaired = 0;
        for (&time, current) in &mut file.minutes {
            if current.incomplete_trades && matched & (1 << ((time - file.hour) / MINUTE)) != 0 {
                *current = candidate.minutes[&time].clone();
                current.incomplete_trades = false;
                repaired += 1;
            }
        }
        if repaired != 0 {
            file.observations = file
                .minutes
                .values()
                .map(|m| m.trade_count.unwrap_or(0) as usize)
                .sum();
        }
        repaired
    }

    async fn bytes(
        &self,
        client: &reqwest::Client,
        pass: Option<&HistoryPass>,
        endpoint: &str,
        instrument: Instrument,
        hour: u64,
    ) -> Result<Option<Bytes>> {
        if let Some((market, time, data)) = &self.recent {
            if *market == instrument && *time == hour {
                return Ok(Some(data.clone()));
            }
        }
        let date =
            DateTime::<Utc>::from_timestamp_millis(hour as i64).ok_or("invalid archive hour")?;
        let path = format!(
            "hyperliquid_futures/{}/{}_trades.parquet",
            date.format("%Y-%m-%d/%H"),
            instrument.base()
        );
        providers::archive_bytes(client, endpoint, &path, pass).await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn recover(
        &mut self,
        client: &reqwest::Client,
        pass: Option<&HistoryPass>,
        endpoint: &str,
        instrument: Instrument,
        source: usize,
        hour: u64,
        existing: Option<FileSummary>,
    ) -> Result<Option<FileSummary>> {
        self.refresh(client, pass, instrument).await?;
        let mut primary = None;
        let existing = existing.filter(|f| {
            f.minutes.values().all(|m| {
                m.volume == 0.0
                    || (m.trade_count.is_some() && m.price_range.is_some() && m.price.is_some())
            })
        });
        let mut file = if let Some(file) = existing {
            file
        } else {
            let Some(data) = self.bytes(client, pass, endpoint, instrument, hour).await? else {
                return Ok(None);
            };
            primary = Some(data.clone());
            tokio::task::spawn_blocking(move || decode(instrument, data, source, hour, 1.0))
                .await
                .map_err(|e| e.to_string())??
        };
        let mut mask = self.matched(&file);
        // Only the next receipt file can supply the ordinary end-of-hour spillover.
        // Read both with one ID set so replayed executions never inflate the total.
        if mask & (1 << 59) == 0 {
            let correction: Result<Option<FileSummary>> = async {
                if primary.is_none() {
                    primary = self.bytes(client, pass, endpoint, instrument, hour).await?;
                }
                let Some(data) = primary.clone() else {
                    return Ok(None);
                };
                let Some(next) = self
                    .bytes(client, pass, endpoint, instrument, hour + HOUR)
                    .await?
                else {
                    return Ok(None);
                };
                tokio::task::spawn_blocking(move || {
                    archive::decode_with_next(instrument, data, Some(next), source, hour, 1.0)
                })
                .await
                .map_err(|e| e.to_string())?
                .map(Some)
            }
            .await;
            match correction {
                Ok(Some(candidate)) => {
                    let matched = self.matched(&candidate);
                    if matched & mask == mask {
                        file = candidate;
                        mask = matched;
                    }
                }
                Err(error) => {
                    tracing::debug!(%error,hour,"adjacent trade archive unavailable; retaining verified minutes")
                }
                Ok(None) => {}
            }
        }
        if let Some(data) = primary {
            self.recent = Some((instrument, hour, data));
        }
        for i in 0..60 {
            let m = file
                .minutes
                .entry(hour + i * MINUTE)
                .or_insert_with(|| Minute {
                    trade_count: Some(0),
                    ..Default::default()
                });
            m.incomplete_trades = mask & (1 << i) == 0;
        }
        file.provider = Provider::HyperliquidCheckedArchive;
        Ok(Some(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finer_counts_isolate_missing_fills_and_confirm_inactive_minutes() {
        let hour = 1_790_812_800_000;
        let mut history = History::default();
        history.counts.insert((15 * MINUTE, hour), 3);
        history.counts.insert((5 * MINUTE, hour), 1);
        history.counts.insert((MINUTE, hour + MINUTE), 2);
        let mut file = FileSummary {
            version: CACHE_VERSION,
            hour,
            source: 15,
            unit: 1.0,
            minutes: Default::default(),
            observations: 1,
            provider: Provider::CryptoHftData,
            validation: Default::default(),
        };
        file.minutes.insert(
            hour,
            Minute {
                trade_count: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(history.matched(&file), 0b11101);
        let time = hour + MINUTE;
        file.minutes.insert(
            time,
            Minute {
                trade_count: Some(0),
                incomplete_trades: true,
                ..Default::default()
            },
        );
        let mut local = BTreeMap::from([(
            time,
            Minute {
                trade_count: Some(1),
                journal_trades: true,
                ..Default::default()
            },
        )]);
        assert_eq!(history.restore_verified(&mut file, &local), 0);
        local.get_mut(&time).unwrap().trade_count = Some(2);
        assert_eq!(history.restore_verified(&mut file, &local), 1);
        assert_eq!(file.observations, 3);
        assert!(file.minutes[&time].journal_trades);
        assert_eq!(history.restore_verified(&mut file, &local), 0);
    }
}
