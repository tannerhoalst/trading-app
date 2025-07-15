// src/lib/trading-charts/pixel_mapper.js

// Define percentage-based panel ratios instead of fixed pixel sizes
export const PRICE_PANEL_RATIO = 0.70; // 70% of available height
export const INDICATOR_PANEL_RATIO = 0.10; // 10% for each indicator

// Calculate dynamic panel heights based on container size
export function calculatePanelHeights(containerHeight) {
  // The container already accounts for the header height
  return {
    pricePanel: Math.floor(containerHeight * PRICE_PANEL_RATIO),
    indicatorPanel: Math.floor(containerHeight * INDICATOR_PANEL_RATIO)
  };
}
