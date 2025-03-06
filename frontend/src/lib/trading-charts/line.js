/**
 * line.js
 *
 * This module handles rendering a line series.
 */

export class Line {
    /**
     * @param {Object} options - Styling options for the line.
     * @param {string} options.lineColor - The color of the line.
     * @param {number} options.lineWidth - The line width in pixels.
     */
    constructor(options = {}) {
      this.options = {
        lineColor: options.lineColor || "#2962FF",
        lineWidth: options.lineWidth || 2,
      };
    }
  
    /**
     * Renders the line series on the canvas.
     *
     * @param {CanvasRenderingContext2D} ctx - The drawing context.
     * @param {Array} data - Array of data points, each with { time, value }.
     * @param {Function} timeToX - Function mapping time (e.g. Unix timestamp) to x-coordinate.
     * @param {Function} valueToY - Function mapping a value (price or indicator) to y-coordinate.
     */
    render(ctx, data, timeToX, valueToY) {
      if (!data || data.length < 2) return;
  
      ctx.strokeStyle = this.options.lineColor;
      ctx.lineWidth = this.options.lineWidth;
      ctx.beginPath();
      ctx.moveTo(timeToX(data[0].time), valueToY(data[0].value));
  
      for (let i = 1; i < data.length; i++) {
        ctx.lineTo(timeToX(data[i].time), valueToY(data[i].value));
      }
  
      ctx.stroke();
    }
  }
  