pub mod binance;
pub mod bybit;
pub(crate) mod coinbase;
pub mod hyperliquid;
pub(crate) mod json;
pub(crate) mod kraken;
pub mod okx;
use crate::domain::{NormalizedTrade, Venue};
#[derive(Default)]
pub(crate) struct ParsedUpdates {
    pub gaps: Vec<(Venue, crate::domain::MarketKind)>,
    pub trades: Vec<NormalizedTrade>,
    pub open_interest: Vec<(Venue, f64, u64)>,
    pub perpetual_prices: Vec<(Venue, f64, u64)>,
}

pub(crate) mod http;

#[cfg(test)]
mod market_tests;
