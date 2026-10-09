// Retain two weeks of candles and indicator inputs for display and the CVD path.
// Rolling bands can display partial history; their anchored VWAP records require a full window.
export const CHART_HISTORY_MINUTES = 14 * 24 * 60;
