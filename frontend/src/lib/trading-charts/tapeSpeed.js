// tapeSpeed.js

export class TapeSpeed {
    /**
     * Creates a new tape speed line renderer.
     * @param {Object} options - Options for styling the tape speed line.
     * @param {string} [options.lineColor="#fff"] - The color of the tape speed line.
     * @param {number} [options.lineWidth=1] - The width of the tape speed line.
     * @param {Array} [options.dashPattern=[]] - Optional dash pattern (e.g., [5, 3]).
     */
    constructor(options = {}) {
      this.options = {
        lineColor: options.lineColor || "#fff",
        lineWidth: options.lineWidth || 1,
        dashPattern: options.dashPattern || [],
      };
      console.log("TapeSpeed options:", this.options);
    }
  
    /**
     * Renders the tape speed line.
     * Assumes that each data point has already been augmented with an x coordinate.
     *
     * @param {CanvasRenderingContext2D} ctx - The canvas rendering context.
     * @param {Array} data - Array of tape speed data objects. Each object should have:
     *    - time: the time value (unused here),
     *    - value: the tape speed value,
     *    - x: (optional) the precomputed x coordinate.
     * @param {Function} xMapper - Fallback: function that takes a data point’s time and returns an x coordinate.
     * @param {Function} yMapper - Function that takes a data point and returns a y coordinate.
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
      // For the first data point, use its precomputed x if available.
      const first = data[0];
      const firstX = first.x !== undefined ? first.x : xMapper(first.time);
      ctx.moveTo(firstX, yMapper(first));
      for (let i = 1; i < data.length; i++) {
        const pt = data[i];
        const x = pt.x !== undefined ? pt.x : xMapper(pt.time);
        ctx.lineTo(x, yMapper(pt));
      }
      ctx.stroke();
      ctx.restore();
    }
  }
  