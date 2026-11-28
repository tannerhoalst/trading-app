//! Explicit identities and venue symbols for supported perpetual markets.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Instrument {
    #[serde(rename = "BTCUSDT")]
    Bitcoin,
    #[serde(rename = "ENAUSDT")]
    Ethena,
}

impl Instrument {
    pub const ALL: [Self; 2] = [Self::Bitcoin, Self::Ethena];

    pub fn from_symbol(symbol: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|market| market.symbol() == symbol)
    }
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTCUSDT",
            Self::Ethena => "ENAUSDT",
        }
    }
    pub const fn base(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC",
            Self::Ethena => "ENA",
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bitcoin => "Bitcoin",
            Self::Ethena => "Ethena",
        }
    }
    pub const fn coinbase_spot(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC-USD",
            Self::Ethena => "ENA-USD",
        }
    }
    pub const fn deribit_perp(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC_USDC-PERPETUAL",
            Self::Ethena => "ENA_USDC-PERPETUAL",
        }
    }
    pub const fn kraken_spot(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC/USD",
            Self::Ethena => "ENA/USD",
        }
    }
    pub const fn kraken_perp(self) -> &'static str {
        match self {
            Self::Bitcoin => "PF_XBTUSD",
            Self::Ethena => "PF_ENAUSD",
        }
    }
    pub const fn okx_spot(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC-USDT",
            Self::Ethena => "ENA-USDT",
        }
    }
    pub const fn okx_perp(self) -> &'static str {
        match self {
            Self::Bitcoin => "BTC-USDT-SWAP",
            Self::Ethena => "ENA-USDT-SWAP",
        }
    }
    pub const fn hyperliquid_spot_token(self) -> &'static str {
        match self {
            Self::Bitcoin => "UBTC",
            Self::Ethena => "UENA",
        }
    }
    pub const fn hyperliquid_spot_archive(self) -> &'static str {
        match self {
            Self::Bitcoin => "UBTC_USDC",
            Self::Ethena => "UENA_USDC",
        }
    }
    pub const fn profile_bin_size(self) -> f64 {
        match self {
            Self::Bitcoin => 50.0,
            Self::Ethena => 0.0001,
        }
    }
    pub const fn price_decimals(self) -> u8 {
        match self {
            Self::Bitcoin => 2,
            Self::Ethena => 5,
        }
    }
    pub const fn price_scale(self) -> f64 {
        match self {
            Self::Bitcoin => 100.0,
            Self::Ethena => 100_000.0,
        }
    }
    pub const fn max_open_interest(self) -> f64 {
        match self {
            Self::Bitcoin => 100_000_000.0,
            Self::Ethena => 100_000_000_000.0,
        }
    }
}
