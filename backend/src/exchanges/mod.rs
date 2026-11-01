pub mod binance;
pub mod bybit;
pub mod hyperliquid;
pub(crate) mod json;
pub mod okx;
use crate::domain::{NormalizedTrade, Venue};
#[derive(Default)]
pub(crate) struct ParsedUpdates {
    pub trades: Vec<NormalizedTrade>,
    pub open_interest: Vec<(Venue, f64, u64)>,
    pub perpetual_prices: Vec<(Venue, f64, u64)>,
}

pub(crate) mod http;
pub(crate) mod premium;

#[cfg(test)]
mod market_tests;
