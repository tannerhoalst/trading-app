//! Normalized funding observations and reported liquidations.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FundingObservation {
    pub(crate) rate_8h: f64,
    pub(crate) time: u64,
}

impl FundingObservation {
    pub(crate) fn new(rate: f64, hours: f64, time: u64) -> Option<Self> {
        if !rate.is_finite() || !hours.is_finite() || hours <= 0.0 || hours > 24.0 || time == 0 {
            return None;
        }
        let rate_8h = rate * 8.0 / hours;
        rate_8h.is_finite().then_some(Self { rate_8h, time })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiquidatedSide {
    Long,
    Short,
}

#[derive(Debug)]
pub(crate) struct Liquidation {
    pub(crate) time: u64,
    pub(crate) notional: f64,
    pub(crate) side: LiquidatedSide,
    pub(crate) key: String,
}
