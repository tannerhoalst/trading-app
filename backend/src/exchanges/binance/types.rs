//! Binance types.
use super::*;
// === Types ===
#[derive(Debug, Deserialize)]
pub(super) struct SpotTrade {
    #[serde(rename = "p")]
    pub(super) price: String,
    #[serde(rename = "q")]
    pub(super) quantity: String,
    #[serde(rename = "m")]
    pub(super) is_buyer_maker: bool,
    #[serde(rename = "T")]
    pub(super) trade_time: u64,
}

#[derive(Debug, Deserialize)]
pub(super) struct PerpTrade {
    #[serde(rename = "p")]
    pub(super) price: String,
    #[serde(rename = "q")]
    pub(super) quantity: String,
    #[serde(rename = "m")]
    pub(super) is_buyer_maker: bool,
    #[serde(rename = "T")]
    pub(super) trade_time: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub(super) struct OpenInterestSample {
    pub(super) value: f64,
    #[serde(default)]
    pub(super) price: Option<f64>,
    pub(super) timestamp_ms: u64,
}

const OPEN_INTEREST_PERIOD_MS: u64 = 5 * 60 * 1_000;
const OPEN_INTEREST_PAGE_LIMIT: u64 = 500;

pub(super) fn open_interest_page_end(start_time: u64, end_time: u64) -> u64 {
    start_time
        .saturating_add(
            OPEN_INTEREST_PERIOD_MS
                .saturating_mul(OPEN_INTEREST_PAGE_LIMIT)
                .saturating_sub(1),
        )
        .min(end_time)
}

#[derive(Debug, Deserialize)]
pub(super) struct StreamMessage {
    pub(super) stream: String,
    pub(super) data: Value,
}

#[derive(Debug)]
pub(super) struct Trade {
    pub(super) price: f64,
    pub(super) quantity: f64,
    pub(super) is_buyer_maker: bool,
    pub(super) timestamp: u64,
}

impl Trade {
    /// Log trade details for debugging
    pub(super) fn log_details(&self, trade_type: &str) {
        debug!(
            "[{}] Trade: price={:.2}, qty={:.8}, buyer_maker={}, time={}",
            trade_type, self.price, self.quantity, self.is_buyer_maker, self.timestamp
        );
    }

    /// Validate trade data
    pub(super) fn is_valid(&self) -> bool {
        self.price > 0.0 && self.quantity > 0.0 && self.timestamp > 0
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct TradeIngestPolicy {
    pub(super) update_connection: bool,
    pub(super) persist: bool,
    pub(super) aggregate_trade_metrics: bool,
}

impl TradeIngestPolicy {
    pub(super) const fn live() -> Self {
        Self {
            update_connection: true,
            persist: true,
            aggregate_trade_metrics: true,
        }
    }

    pub(super) const fn backfill() -> Self {
        Self {
            update_connection: false,
            persist: true,
            aggregate_trade_metrics: false,
        }
    }
}

pub(super) enum TradeInput {
    Raw(Value),
    Prepared(Trade, TradeIngestPolicy),
}

pub(super) struct TradeEnvelope {
    pub(super) trade: Trade,
    pub(super) policy: TradeIngestPolicy,
}

#[derive(Clone)]
pub(super) struct TradePipeline {
    pub(super) tx: mpsc::Sender<TradeInput>,
}

impl TradePipeline {
    pub(super) fn try_send_raw(
        &self,
        value: Value,
    ) -> std::result::Result<(), mpsc::error::TrySendError<TradeInput>> {
        self.tx.try_send(TradeInput::Raw(value))
    }

    pub(super) async fn send_prepared(
        &self,
        trade: Trade,
        policy: TradeIngestPolicy,
    ) -> std::result::Result<(), mpsc::error::SendError<TradeInput>> {
        self.tx.send(TradeInput::Prepared(trade, policy)).await
    }
}

impl TryFrom<SpotTrade> for Trade {
    type Error = TradingError;

    fn try_from(st: SpotTrade) -> Result<Self> {
        let price = st.price.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid spot price: {}", st.price))
        })?;
        let quantity = st.quantity.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid spot quantity: {}", st.quantity))
        })?;

        if price <= 0.0 || quantity <= 0.0 {
            return Err(TradingError::InvalidTradeData(format!(
                "Non-positive spot trade values p={} q={}",
                price, quantity
            )));
        }

        Ok(Self {
            price,
            quantity,
            is_buyer_maker: st.is_buyer_maker,
            timestamp: st.trade_time,
        })
    }
}

impl TryFrom<PerpTrade> for Trade {
    type Error = TradingError;

    fn try_from(pt: PerpTrade) -> Result<Self> {
        let price = pt.price.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid perp price: {}", pt.price))
        })?;
        let quantity = pt.quantity.parse::<f64>().map_err(|_| {
            TradingError::InvalidTradeData(format!("Invalid perp quantity: {}", pt.quantity))
        })?;

        if price <= 0.0 || quantity <= 0.0 {
            return Err(TradingError::InvalidTradeData(format!(
                "Non-positive perp trade values p={} q={}",
                price, quantity
            )));
        }

        Ok(Self {
            price,
            quantity,
            is_buyer_maker: pt.is_buyer_maker,
            timestamp: pt.trade_time,
        })
    }
}
