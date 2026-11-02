// Retain two weeks of candles and indicator inputs for display.
// Rolling bands can display partial history; their anchored VWAP records require a full window.
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;

// Hidden price and trade-flow context: a full 2,016-candle 5m window plus alignment padding.
// Keep in sync with backend/src/storage/minute_buffer.rs.
export const PRICE_HISTORY_MINUTES = CHART_HISTORY_MINUTES + 2016 * 5 + 5;
