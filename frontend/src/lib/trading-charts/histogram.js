/**
 * histogram.js
 *
 * This module handles rendering a histogram series.
 */

export class Histogram {
    /**
     * @param {Object} options - Styling options for the histogram.
     * @param {string} options.barColor - Default color for bars.
     * @param {number} options.barWidth - Width of each histogram bar in pixels.
     * @param {string} options.upColor - (Optional) Color for "up" bars.
     * @param {string} options.downColor - (Optional) Color for "down" bars.
     */
    constructor(options = {}) {
      this.options = {
        barColor: options.barColor || "#26a69a",
        barWidth: options.barWidth || 5,
        // You can optionally choose different colors based on conditions.
        upColor: options.upColor || "#26a69a",
        downColor: options.downColor || "#ef5350",
      };
    }
  
    /**
     * Renders the histogram on the canvas.
     *
     * @param {CanvasRenderingContext2D} ctx - The drawing context.
     * @param {Array} data - Array of histogram data points { time, value, color (optional) }.
     * @param {Function} timeToX - Function mapping time to x-coordinate.
     * @param {Function} valueToY - Function mapping the histogram value to a y-coordinate.
     * @param {number} baseY - The y-coordinate corresponding to a zero value (typically the bottom of the histogram area).
     */
    render(ctx, data, timeToX, valueToY, baseY) {
      for (const bar of data) {
        // Calculate the x-coordinate (centered on the time point).
        const x = timeToX(bar.time) - this.options.barWidth / 2;
        // Get the y-coordinate for the bar's value.
        const y = valueToY(bar.value);
        // Calculate the height from the y-coordinate to baseY.
        const height = baseY - y;
        // Determine the fill color: if a color is provided in the data, use that; otherwise, use default.
        const fillColor = bar.color || this.options.barColor;
        ctx.fillStyle = fillColor;
        ctx.fillRect(x, y, this.options.barWidth, height);
      }
    }
  }
  