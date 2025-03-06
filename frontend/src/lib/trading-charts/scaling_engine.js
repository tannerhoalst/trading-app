/**
 * scaling_engine.js
 *
 * A basic scaling engine that manages conversion from data space (time and price)
 * to pixel coordinates. It holds the visible ranges (time and price) along with the chart dimensions.
 */
export class ScalingEngine {
    /**
     * @param {Object} config - Configuration options.
     * @param {number} config.startTime - The start time (in seconds) for the visible range.
     * @param {number} config.endTime - The end time (in seconds) for the visible range.
     * @param {number} config.minPrice - The lowest price visible.
     * @param {number} config.maxPrice - The highest price visible.
     * @param {number} config.width - The total width of the chart in pixels.
     * @param {number} config.height - The total height of the chart in pixels.
     * @param {number} [config.rightMargin=40] - The margin reserved on the right for the price axis.
     */
    constructor({ startTime, endTime, minPrice, maxPrice, width, height, rightMargin = 40 }) {
      this.startTime = startTime;
      this.endTime = endTime;
      this.minPrice = minPrice;
      this.maxPrice = maxPrice;
      this.rightMargin = rightMargin;
      // The time axis will occupy the width minus the reserved right margin.
      this.width = width - rightMargin;
      this.height = height;
    }
  
    /**
     * Converts a time value (in seconds) to an x-coordinate (in pixels).
     *
     * @param {number} time - Time in seconds.
     * @returns {number} x-coordinate in pixels.
     */
    timeToX(time) {
      const totalDuration = this.endTime - this.startTime;
      const relativeTime = time - this.startTime;
      return (relativeTime / totalDuration) * this.width;
    }
  
    /**
     * Converts a price value to a y-coordinate (in pixels).
     * Higher prices map to smaller y values (toward the top of the canvas).
     *
     * @param {number} price - The price value.
     * @returns {number} y-coordinate in pixels.
     */
    priceToY(price) {
      const range = this.maxPrice - this.minPrice;
      const relativePrice = price - this.minPrice;
      // Invert y so that higher prices appear at the top.
      return this.height - (relativePrice / range) * this.height;
    }
  
    /**
     * Updates the visible time range.
     *
     * @param {number} startTime - New start time (in seconds).
     * @param {number} endTime - New end time (in seconds).
     */
    updateTimeRange(startTime, endTime) {
      this.startTime = startTime;
      this.endTime = endTime;
    }
  
    /**
     * Updates the visible price range.
     *
     * @param {number} minPrice - New minimum price.
     * @param {number} maxPrice - New maximum price.
     */
    updatePriceRange(minPrice, maxPrice) {
      this.minPrice = minPrice;
      this.maxPrice = maxPrice;
    }
  
    /**
     * Updates the dimensions of the chart.
     *
     * @param {number} totalWidth - New total width (including the right margin).
     * @param {number} height - New height.
     */
    updateDimensions(totalWidth, height) {
      this.width = totalWidth - this.rightMargin;
      this.height = height;
    }
  }
  