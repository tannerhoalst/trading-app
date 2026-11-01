//! Simple, efficient error handling for the trading backend

use thiserror::Error;

#[derive(Error, Debug)]
pub enum TradingError {
    #[error("WebSocket error: {0}")]
    WebSocketError(String),

    #[error("Storage error: {0}")]
    StorageError(#[from] std::io::Error),

    #[error("history paused for unselected market {0}")]
    HistoryNotSelected(String),

    #[error("API error: {0}")]
    ApiError(String),

    #[error("Serialization error: {0}")]
    SerializationError(#[from] serde_json::Error),

    #[error("Invalid trade data: {0}")]
    InvalidTradeData(String),

    #[error("Circuit breaker open: {0}")]
    CircuitBreakerOpen(String),

    #[error("Rate limit exceeded: {0}")]
    RateLimitExceeded(String),

    #[error("Metrics error: {0}")]
    MetricsError(String),

    #[error("Configuration error: {0}")]
    ConfigError(String),

    #[error("Buffer overflow")]
    BufferOverflow,

    #[error("Data gap detected: start={0}, end={1}")]
    DataGap(u64, u64),

    #[error("System error: {0}")]
    SystemError(String),
}

pub type Result<T> = std::result::Result<T, TradingError>;
