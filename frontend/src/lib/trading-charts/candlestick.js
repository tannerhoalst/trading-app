/**
 * candlestick.js
 * 
 * This module handles rendering individual candlestick elements.
 * Customize options like colors, widths, gaps, etc.
 */
export class Candlestick {
  /**
   * @param {Object} options - Styling options for candlesticks.
   * @param {string} options.upColor - Fill color when close >= open.
   * @param {string} options.downColor - Fill color when close < open.
   * @param {string} options.borderUpColor - Border color for upward candles.
   * @param {string} options.borderDownColor - Border color for downward candles.
   * @param {string} options.wickUpColor - Wick color for upward candles.
   * @param {string} options.wickDownColor - Wick color for downward candles.
   * @param {number} options.width - Default candle body width (in CSS pixels).
   *                                 (For a 1 physical pixel body on a dpr device,
   *                                  set this to 1/(devicePixelRatio)).
   * @param {number} [options.gap=0] - Gap between candle bodies, as an integer number of physical pixels.
   */
  constructor(options = {}) {
    this.options = {
      upColor: options.upColor || "#4bffb5",
      downColor: options.downColor || "#ff4976",
      borderUpColor: options.borderUpColor || "#4bffb5",
      borderDownColor: options.borderDownColor || "#ff4976",
      wickUpColor: options.wickUpColor || "#838ca1",
      wickDownColor: options.wickDownColor || "#838ca1",
      width: options.width || 1,
      gap: options.gap !== undefined ? options.gap : 0,
    };
  }

  /**
   * Renders a single candlestick.
   *
   * @param {CanvasRenderingContext2D} ctx - The canvas drawing context.
   * @param {number} x - The x-coordinate (in CSS pixels) representing the center of the candle.
   * @param {Object} candle - An object with price data.
   * @param {number} candle.open - The open price.
   * @param {number} candle.high - The high price.
   * @param {number} candle.low - The low price.
   * @param {number} candle.close - The close price.
   * @param {Function} yMapper - A function mapping a price to a y-coordinate (in CSS pixels).
   * @param {number} [availableWidth] - Optional: maximum allowed width (in CSS pixels) for this candle.
   * @param {number|null} [prevEdge=null] - The right edge (in CSS pixels) of the previous candle.
   * @returns {number} The right edge (in CSS pixels) of this candle for subsequent calculations.
   */
  render(ctx, x, candle, yMapper, availableWidth, prevEdge = null) {
    const { open, high, low, close } = candle;
    const { upColor, downColor, wickUpColor, wickDownColor, width, gap } = this.options;
    
    // Use availableWidth (in CSS pixels) or the default width.
    const candleWidthCss = (typeof availableWidth === "number") ? availableWidth : width;
    
    // Retrieve the devicePixelRatio from the canvas transform.
    const dpr = ctx.getTransform().a;
    // Convert the gap from physical pixels to CSS pixels.
    const gapCss = gap / dpr;
    
    // Compute the left coordinate without rounding to avoid off-by-one gaps.
    // (If gap is 0, then left = x - candleWidthCss/2 exactly.)
    let left = x - (candleWidthCss + gapCss) / 2;
    const right = left + candleWidthCss;
    // (Optionally, you could adjust using prevEdge if you want candles to pack exactly,
    //  but for a hard-coded layout you might simply ignore it.)
    
    // Map prices to y-coordinates (in CSS pixels).
    const openY  = Math.round(yMapper(open));
    const closeY = Math.round(yMapper(close));
    const highY  = Math.round(yMapper(high));
    const lowY   = Math.round(yMapper(low));
    
    // --- Draw the candle body ---
    const bodyTop = Math.min(openY, closeY);
    const bodyBottom = Math.max(openY, closeY);
    let bodyHeight = bodyBottom - bodyTop;
    if (bodyHeight < 1) {
      bodyHeight = 1; // Ensure at least 1 CSS pixel height.
    }
    const fillColor = close >= open ? upColor : downColor;
    ctx.fillStyle = fillColor;
    ctx.fillRect(left, bodyTop, candleWidthCss, bodyHeight);
    
    // --- Draw the wick ---
    // For a physical 1px wick, compute its CSS width as 1/dpr.
    const wickWidth = 1 / dpr;
    const wickLeft = x - wickWidth / 2;
    const upperWickHeight = bodyTop - highY;
    if (upperWickHeight > 0) {
      ctx.fillStyle = wickUpColor;
      ctx.fillRect(wickLeft, highY, wickWidth, upperWickHeight);
    }
    const lowerWickHeight = lowY - bodyBottom;
    if (lowerWickHeight > 0) {
      ctx.fillStyle = wickDownColor;
      ctx.fillRect(wickLeft, bodyBottom, wickWidth, lowerWickHeight);
    }
    
    return right;
  }
}
