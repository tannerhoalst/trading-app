// line.js

export class Line {
  /**
   * Creates a new line renderer.
   * @param {Object} options - Options for line styling.
   * @param {string} [options.lineColor="#00FF00"] - Color for the line.
   * @param {number} [options.lineWidth=1] - Width of the line.
   * @param {Array} [options.dashPattern=[]] - Optional dash pattern (e.g., [5, 3]).
   */
  constructor(options = {}) {
    this.options = {
      lineColor: options.lineColor || "#00FF00",
      lineWidth: options.lineWidth || 1,
      dashPattern: options.dashPattern || [],
    };
    console.log("Line options:", this.options);
  }

  /**
   * Renders a line based on the provided data.
   *
   * @param {CanvasRenderingContext2D} ctx - The canvas rendering context.
   * @param {Array} data - Array of data points (each should have { time, value }).
   * @param {Function} xMapper - Function to convert a time value to an x-coordinate.
   * @param {Function} yMapper - Function to convert a value to a y-coordinate.
   */
  render(ctx, data, xMapper, yMapper) {
    if (!data || data.length === 0) return;
    ctx.save();
    ctx.strokeStyle = this.options.lineColor;
    ctx.lineWidth = this.options.lineWidth;
    if (this.options.dashPattern.length > 0) {
      ctx.setLineDash(this.options.dashPattern);
    }
    ctx.beginPath();
    // Move to the first data point.
    const firstPoint = data[0];
    ctx.moveTo(xMapper(firstPoint.time), yMapper(firstPoint.value));
    // Draw the line through subsequent points.
    for (let i = 1; i < data.length; i++) {
      const point = data[i];
      ctx.lineTo(xMapper(point.time), yMapper(point.value));
    }
    ctx.stroke();
    ctx.restore();
  }
}
