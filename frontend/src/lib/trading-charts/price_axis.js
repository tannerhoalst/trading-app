/**
 * price_axis.js
 * 
 * This module provides a basic price axis that converts
 * a price value to a y-coordinate, given a minimum and maximum price
 * and the chart’s height. In canvas coordinates, y=0 is at the top.
 */

export class PriceAxis {
    /**
     * @param {Object} config
     * @param {number} config.minPrice - The lowest price in the visible range.
     * @param {number} config.maxPrice - The highest price in the visible range.
     * @param {number} config.height - The height of the chart in pixels.
     */
    constructor({ minPrice, maxPrice, height }) {
      this.minPrice = minPrice;
      this.maxPrice = maxPrice;
      this.height = height;
    }
  
    /**
     * Converts a price value to a y-coordinate.
     * Higher prices map to lower y values (closer to the top).
     *
     * @param {number} price - The price value.
     * @returns {number} y-coordinate in pixels.
     */
    priceToY(price) {
      const range = this.maxPrice - this.minPrice;
      const relativePrice = price - this.minPrice;
      // Invert the y-coordinate so that higher price is at the top.
      return this.height - (relativePrice / range) * this.height;
    }
  
    /**
     * Generates tick marks for the price axis.
     *
     * @param {number} tickCount - Number of ticks to generate.
     * @returns {Array<{ price: number, y: number }>}
     */
    generateTicks(tickCount = 5) {
      const ticks = [];
      const interval = (this.maxPrice - this.minPrice) / tickCount;
      for (let i = 0; i <= tickCount; i++) {
        const price = this.minPrice + i * interval;
        ticks.push({ price, y: this.priceToY(price) });
      }
      return ticks;
    }
  }
  