use thiserror::Error;

/// Professional error types for the trading backend
#[derive(Error, Debug)]
pub enum TradingError {
    #[error("WebSocket connection error: {0}")]
    WebSocketError(String),

    #[error("Data storage error: {0}")]
    StorageError(#[from] std::io::Error),

    #[error("Serialization error: {0}")]
    SerializationError(#[from] serde_json::Error),

    #[error("API request failed: {0}")]
    ApiError(#[from] reqwest::Error),

    #[error("Invalid trade data: {reason}")]
    InvalidTradeData { reason: String },

    #[error("Circuit breaker open for {service}")]
    CircuitBreakerOpen { service: String },

    #[error("Rate limit exceeded: {limit} requests per {window_seconds} seconds")]
    RateLimitExceeded { limit: u32, window_seconds: u64 },

    #[error("Buffer overflow: max size {max_size} exceeded")]
    BufferOverflow { max_size: usize },

    #[error("Historical data gap detected: {gap_ms}ms between {start} and {end}")]
    DataGap { gap_ms: u64, start: u64, end: u64 },

    #[error("Invalid configuration: {0}")]
    ConfigError(String),

    #[error("Metrics collection error: {0}")]
    MetricsError(String),

    #[error("Channel send error")]
    ChannelError,
}

impl From<tokio::sync::broadcast::error::SendError<String>> for TradingError {
    fn from(_: tokio::sync::broadcast::error::SendError<String>) -> Self {
        TradingError::ChannelError
    }
}

pub type Result<T> = std::result::Result<T, TradingError>;
