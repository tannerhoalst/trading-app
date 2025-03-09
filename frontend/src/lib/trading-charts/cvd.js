// cvd.js

import { Candlestick } from './candlestick.js';

export class CVD {
  /**
   * @param {Object} options - Configuration options for the CVD renderer.
   * @param {number} [options.width=5] - Width of each candlestick in pixels.
   * @param {number} [options.gap=1] - Gap in pixels between candlesticks.
   * @param {string} [options.upColor="#4bffb5"] - Color for bullish (up) candles.
   * @param {string} [options.downColor="#ff4976"] - Color for bearish (down) candles.
   */
  constructor(options = {}) {
    this.options = {
      width: options.width || 5,
      gap: options.gap || 1,
      upColor: options.upColor || "#4bffb5",
      downColor: options.downColor || "#ff4976",
      ...options
    };

    // Reuse your existing candlestick renderer.
    this.candleRenderer = new Candlestick({
      width: this.options.width,
      gap: this.options.gap,
      upColor: this.options.upColor,
      downColor: this.options.downColor
    });
  }

  /**
   * Renders the CVD candlestick chart.
   *
   * @param {CanvasRenderingContext2D} ctx - The canvas 2D context.
   * @param {Array} cvdData - Array of CVD candlestick data objects, each with at least { time, open, high, low, close }.
   * @param {number} x - The x coordinate of the panel’s top-left corner.
   * @param {number} y - The y coordinate of the panel’s top-left corner.
   * @param {number} width - The width of the panel.
   * @param {number} height - The height of the panel.
   * @param {number} [panTimeOffset=0] - Horizontal pan offset (if any).
   */
  render(ctx, cvdData, x, y, width, height, panTimeOffset = 0) {
    if (!cvdData || cvdData.length === 0) return;

    // Compute the min and max values from the CVD data for scaling.
    let minVal = Infinity, maxVal = -Infinity;
    cvdData.forEach(candle => {
      minVal = Math.min(minVal, candle.low);
      maxVal = Math.max(maxVal, candle.high);
    });
    const range = maxVal - minVal || 1;

    // Render each CVD candlestick.
    cvdData.forEach((candle, i) => {
      // Calculate the center x position for this candlestick.
      const candleWidth = this.options.width;
      const gap = this.options.gap;
      const xCenter = x + i * (candleWidth + gap) + candleWidth / 2 + panTimeOffset;

      // Create a mapper to convert price values to canvas y coordinates.
      const yMapper = (price) => {
        // Map price values: the lowest value maps to the bottom of the panel,
        // and the highest maps to the top.
        return y + height - ((price - minVal) / range) * height;
      };

      // Render the candlestick using your existing module.
      this.candleRenderer.render(ctx, xCenter, candle, yMapper, candleWidth);
    });
  }
}
