// Retain two weeks of candles and indicator inputs for display and the CVD path.
// Rolling bands can display partial history; their anchored VWAP records require a full window.
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;

// Hidden price-only context: a full 1,440-candle 5m window plus one bucket for alignment.
// Keep in sync with backend/src/storage/minute_buffer.rs.
export const PRICE_HISTORY_MINUTES = CHART_HISTORY_MINUTES + 1440 * 5 + 5;
