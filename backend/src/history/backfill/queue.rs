//! Choose the next hour at each request boundary, using the current clock.
use super::*;

#[derive(Default)]
pub(super) struct WorkQueue {
    attempted: BTreeMap<(u64, usize), u64>,
    dispatches: u64,
}

pub(super) fn end(now: u64) -> u64 {
    now.saturating_sub(15 * MINUTE) / HOUR * HOUR
}

/// Coverage reporting and dispatch must agree even while retries are deferred.
pub(super) fn required(
    now: u64,
    hour: u64,
    spec: Source,
    local_hours: &BTreeMap<u64, usize>,
) -> bool {
    spec.kind != Kind::Retired
        && hour >= source_start(now, spec.kind)
        && hour < end(now)
        && !(spec.spot && local_hours.get(&hour) == Some(&60))
}

pub(super) fn recent_start(now: u64) -> u64 {
    end(now).saturating_sub(2 * HOUR)
}

impl WorkQueue {
    pub fn next(
        &mut self,
        now: u64,
        files: &BTreeMap<(u64, usize), FileSummary>,
        local_hours: &BTreeMap<u64, usize>,
    ) -> Option<(u64, usize)> {
        let start = source_start(now, Kind::Trades);
        let end = end(now);
        self.attempted
            .retain(|(hour, _), until| *hour >= start && *until > now);
        let sources = sources();
        (start..end)
            .step_by(HOUR as usize)
            .flat_map(|hour| {
                sources
                    .iter()
                    .enumerate()
                    .map(move |(index, spec)| (hour, index, spec))
            })
            .filter(|&(hour, index, spec)| {
                required(now, hour, *spec, local_hours)
                    && !self.attempted.contains_key(&(hour, index))
                    && files.get(&(hour, index)).is_none_or(|f| f.due(now))
            })
            .min_by_key(|&(hour, index, _)| {
                // Recent gaps/corrections first, then missing older inputs, then aged
                // cache validation. Oldest validation time prevents starvation.
                let file = files.get(&(hour, index));
                let validation_turn = self.dispatches % 5 == 4;
                let gap = file.is_none_or(FileSummary::incomplete_binance_oi);
                let priority = if hour >= recent_start(now) {
                    0
                } else if gap != validation_turn {
                    1
                } else {
                    2
                };
                (
                    priority,
                    if gap {
                        0
                    } else {
                        file.unwrap().validation.checked_at_ms
                    },
                    std::cmp::Reverse(hour),
                    index,
                )
            })
            .map(|(hour, index, _)| (hour, index))
    }

    pub fn attempted(&mut self, hour: u64, source: usize, now: u64) {
        // Failed/missing inputs are retryable without looping on the same job.
        self.dispatches = self.dispatches.wrapping_add(1);
        self.attempted.insert((hour, source), now + 15 * MINUTE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newly_eligible_recent_hours_preempt_older_work_and_retries_are_deferred() {
        let now = 1_790_812_800_000 + 30 * MINUTE;
        let end = end(now);
        let mut queue = WorkQueue::default();
        let files = BTreeMap::new();
        let local = BTreeMap::new();
        for hour in [end - HOUR, end - 2 * HOUR] {
            for source in 0..sources().len() {
                queue.attempted(hour, source, now);
            }
        }
        assert_eq!(queue.next(now, &files, &local), Some((end - 3 * HOUR, 0)));
        queue.attempted(end - 3 * HOUR, 0, now);
        assert_eq!(queue.next(now, &files, &local), Some((end - 3 * HOUR, 1)));
        assert_eq!(queue.next(now + HOUR, &files, &local), Some((end, 0)));
    }
    #[test]
    fn old_fallback_cache_is_due_for_reconciliation_after_missing_inputs() {
        let now = 1_790_812_800_000 + 30 * MINUTE;
        let mut files = BTreeMap::new();
        for hour in (source_start(now, Kind::Trades)..end(now)).step_by(HOUR as usize) {
            for (index, spec) in sources()
                .iter()
                .enumerate()
                .filter(|(_, s)| s.kind != Kind::Retired)
            {
                let mut file = FileSummary {
                    version: CACHE_VERSION,
                    hour,
                    source: index,
                    unit: spec.unit(0.01),
                    minutes: BTreeMap::new(),
                    observations: 0,
                    provider: if spec.hyperliquid_perp() {
                        Provider::HyperliquidCheckedArchive
                    } else {
                        Provider::CryptoHftData
                    },
                    validation: Default::default(),
                };
                if spec.venue == Venue::Binance as usize && spec.kind == Kind::Oi {
                    for time in (hour..hour + HOUR).step_by((5 * MINUTE) as usize) {
                        file.minutes.entry(time).or_default().oi = Some(Timed { time, value: 1.0 });
                    }
                }
                file.revalidate(None, now).unwrap();
                files.insert((hour, index), file);
            }
        }
        let old_hour = end(now) - 5 * HOUR;
        files
            .get_mut(&(old_hour, 5))
            .unwrap()
            .validation
            .checked_at_ms = now - HOUR;
        let mut queue = WorkQueue::default();
        assert_eq!(
            queue.next(now, &files, &BTreeMap::new()),
            Some((old_hour, 5))
        );
        queue.attempted(old_hour, 5, now);
        assert_eq!(queue.next(now, &files, &BTreeMap::new()), None);
        assert_eq!(
            queue.next(now + 15 * MINUTE, &files, &BTreeMap::new()),
            Some((old_hour, 5))
        );
    }
    #[test]
    fn missing_old_archives_cannot_starve_cache_revalidation() {
        let now = 1_790_812_800_000 + 30 * MINUTE;
        let mut queue = WorkQueue::default();
        for hour in [end(now) - HOUR, end(now) - 2 * HOUR] {
            for source in 0..sources().len() {
                queue.attempted(hour, source, now);
            }
        }
        let hour = end(now) - 5 * HOUR;
        let mut cached = FileSummary {
            version: CACHE_VERSION,
            hour,
            source: 5,
            unit: 1.0,
            minutes: BTreeMap::new(),
            observations: 0,
            provider: Provider::CryptoHftData,
            validation: Default::default(),
        };
        cached.revalidate(None, now - HOUR).unwrap();
        let files = BTreeMap::from([((hour, 5), cached)]);
        let mut selected = false;
        for _ in 0..5 {
            let job = queue.next(now, &files, &BTreeMap::new()).unwrap();
            selected |= job == (hour, 5);
            queue.attempted(job.0, job.1, now);
        }
        assert!(
            selected,
            "an overdue cached hour must progress despite thousands of missing hours"
        );
    }
}
