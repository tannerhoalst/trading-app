//! Heartbeat ownership follows one socket, never the longer-lived market session.
use std::time::Duration;
use tokio::time::Instant;

pub(super) struct Heartbeat {
    interval: Duration,
    timeout: Duration,
    next_ping: Instant,
    sequence: u64,
    pending: Option<([u8; 8], Instant)>,
}

impl Heartbeat {
    pub(super) fn new(interval_secs: u64, timeout_secs: u64) -> Self {
        Self {
            interval: Duration::from_secs(interval_secs.max(1)),
            timeout: Duration::from_secs(timeout_secs),
            next_ping: Instant::now(),
            sequence: 0,
            pending: None,
        }
    }

    pub(super) fn deadline(&self) -> Instant {
        self.pending
            .map_or(self.next_ping, |(_, deadline)| deadline)
    }

    /// Never replace an outstanding ping: doing so would extend its timeout forever.
    pub(super) fn poll(&mut self, now: Instant) -> Result<Option<[u8; 8]>, ()> {
        if let Some((_, deadline)) = self.pending {
            return if now >= deadline { Err(()) } else { Ok(None) };
        }
        if now < self.next_ping {
            return Ok(None);
        }
        self.sequence = self.sequence.wrapping_add(1);
        let payload = self.sequence.to_be_bytes();
        self.next_ping = now + self.interval;
        if !self.timeout.is_zero() {
            self.pending = Some((payload, now + self.timeout));
        }
        Ok(Some(payload))
    }

    pub(super) fn acknowledge(&mut self, payload: &[u8], now: Instant) {
        if self
            .pending
            .is_some_and(|(expected, deadline)| payload == expected && now < deadline)
        {
            self.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_socket_recovers_after_fourteen_hour_interruption() {
        let mut old = Heartbeat::new(30, 10);
        let before = Instant::now() - Duration::from_secs(14 * 3600);
        old.next_ping = before;
        old.poll(before).unwrap().unwrap();
        assert!(old.poll(Instant::now()).is_err());

        let mut replacement = Heartbeat::new(30, 10);
        let now = Instant::now();
        let ping = replacement.poll(now).unwrap().unwrap();
        replacement.acknowledge(&ping, now + Duration::from_secs(1));
        assert!(replacement
            .poll(now + Duration::from_secs(30))
            .unwrap()
            .is_some());
    }

    #[test]
    fn pong_deadline_is_independent_of_ping_interval_and_repeated_ticks() {
        for interval in [1, 60] {
            let mut heartbeat = Heartbeat::new(interval, 10);
            let now = Instant::now();
            heartbeat.poll(now).unwrap().unwrap();
            for seconds in 1..10 {
                assert!(heartbeat
                    .poll(now + Duration::from_secs(seconds))
                    .unwrap()
                    .is_none());
            }
            assert_eq!(heartbeat.deadline(), now + Duration::from_secs(10));
            assert!(heartbeat.poll(heartbeat.deadline()).is_err());
        }
    }

    #[test]
    fn only_matching_timely_pong_clears_outstanding_ping() {
        let mut heartbeat = Heartbeat::new(1, 10);
        let now = Instant::now();
        let first = heartbeat.poll(now).unwrap().unwrap();
        heartbeat.acknowledge(&[99], now);
        assert!(heartbeat.pending.is_some());
        heartbeat.acknowledge(&first, now + Duration::from_secs(1));
        assert!(heartbeat.pending.is_none());
        let second = heartbeat
            .poll(now + Duration::from_secs(2))
            .unwrap()
            .unwrap();
        heartbeat.acknowledge(&first, now + Duration::from_secs(3));
        assert!(heartbeat.pending.is_some());
        heartbeat.acknowledge(&second, now + Duration::from_secs(12));
        assert!(heartbeat.poll(now + Duration::from_secs(12)).is_err());
    }

    #[test]
    fn explicitly_disabled_pong_timeout_keeps_periodic_pings() {
        let mut heartbeat = Heartbeat::new(1, 0);
        let now = Instant::now();
        heartbeat.poll(now).unwrap().unwrap();
        assert!(heartbeat
            .poll(now + Duration::from_secs(2))
            .unwrap()
            .is_some());
    }
}
