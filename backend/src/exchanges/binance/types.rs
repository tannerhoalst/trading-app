//! Binance types.
use super::*;
// === Types ===
#[derive(Debug, Deserialize)]
pub(super) struct SpotTrade {
    #[serde(rename = "t")]
    pub(super) trade_id: u64,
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
    #[serde(rename = "t")]
    pub(super) trade_id: u64,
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
    #[serde(default)]
    pub(super) received_at_ms: u64,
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
    pub(super) received_at_ms: u64,
    pub(super) id: Option<u64>,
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
    Raw(Value, u64),
    Prepared(Trade, TradeIngestPolicy),
}

pub(super) struct TradeEnvelope {
    pub(super) trade_id: Option<u64>,
    pub(super) trade: Trade,
    pub(super) policy: TradeIngestPolicy,
}

#[derive(Clone)]
pub(super) struct TradePipeline {
    pub(super) tx: mpsc::Sender<TradeInput>,
}

impl TradePipeline {
    pub(super) async fn send_raw(
        &self,
        value: Value,
        received_at_ms: u64,
    ) -> std::result::Result<(), mpsc::error::SendError<TradeInput>> {
        self.tx.send(TradeInput::Raw(value, received_at_ms)).await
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
            received_at_ms: current_unix_time(),
            price,
            quantity,
            id: Some(st.trade_id),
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
            received_at_ms: current_unix_time(),
            price,
            quantity,
            id: Some(pt.trade_id),
            is_buyer_maker: pt.is_buyer_maker,
            timestamp: pt.trade_time,
        })
    }
}

/// Track the raw spot trade sequence independently of REST backfills and market activity.
#[derive(Default)]
pub(super) struct SpotTradeSequence {
    last: Option<(u64, u64)>,
}

impl SpotTradeSequence {
    pub(super) fn observe(&mut self, id: u64, timestamp: u64) -> Option<(u64, u64)> {
        let previous = self.last;
        if previous.is_some_and(|(last_id, _)| id <= last_id) {
            return None;
        }
        self.last = Some((id, timestamp));
        previous.and_then(|(last_id, last_timestamp)| {
            (id.saturating_sub(last_id) > 1).then_some((last_timestamp.min(timestamp), timestamp))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_sequence_distinguishes_quiet_markets_from_missing_trades() {
        let mut sequence = SpotTradeSequence::default();
        assert_eq!(sequence.observe(100, 1_000), None);
        // No trades occurred during a long quiet period.
        assert_eq!(sequence.observe(101, 61_000), None);
        // A missing trade is detected even within a single millisecond.
        assert_eq!(sequence.observe(103, 61_000), Some((61_000, 61_000)));
        // Duplicates or late messages must not move the sequence backwards.
        assert_eq!(sequence.observe(101, 1_000), None);
        assert_eq!(sequence.observe(104, 61_001), None);
        assert_eq!(sequence.observe(107, 61_002), Some((61_001, 61_002)));
    }

    #[test]
    fn spot_payload_keeps_the_exchange_trade_id() {
        let raw: SpotTrade = serde_json::from_value(json!({
            "t": 123, "p": "0.18735", "q": "12", "m": false, "T": 1000
        }))
        .unwrap();
        assert_eq!(raw.trade_id, 123);
        assert!(Trade::try_from(raw).unwrap().is_valid());
    }
}
