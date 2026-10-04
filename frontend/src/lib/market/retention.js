// Retain two weeks of candles and indicator inputs for display and the CVD path.
// This is retention, not a warm-up requirement: indicators use available data immediately.
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;
