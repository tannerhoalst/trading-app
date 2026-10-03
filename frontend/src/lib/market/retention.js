// Extra display history allows older candles to retain their preceding CVD path.
// This is retention, not a warm-up requirement: indicators use available data immediately.
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;
