/// Get current Unix timestamp in milliseconds
pub fn current_unix_time() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// Unix seconds, for persisted candle keys. Never inferred from numeric magnitude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnixSeconds(pub u64);

/// Unix milliseconds, used by exchange observations and the chart protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct UnixMillis(pub u64);

impl UnixSeconds {
    pub fn to_millis(self) -> UnixMillis {
        UnixMillis(
            self.0
                .checked_mul(1_000)
                .expect("Unix seconds overflow milliseconds"),
        )
    }
}
impl UnixMillis {
    pub const fn to_seconds(self) -> UnixSeconds {
        UnixSeconds(self.0 / 1_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_are_explicit_even_near_the_epoch() {
        assert_eq!(UnixSeconds(60).to_millis(), UnixMillis(60_000));
        assert_eq!(UnixMillis(60_000).to_seconds(), UnixSeconds(60));
        assert_eq!(serde_json::to_string(&UnixMillis(60)).unwrap(), "60");
    }
}
