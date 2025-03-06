/**
 * time_axis.js
 * 
 * This module provides a basic time axis that converts
 * a time value (for example, Unix timestamp in seconds)
 * to an x-coordinate, given a start and end time and chart width.
 */

export class TimeAxis {
    /**
     * @param {Object} config
     * @param {number} config.startTime - The earliest time (in seconds).
     * @param {number} config.endTime - The latest time (in seconds).
     * @param {number} config.width - The width of the chart in pixels.
     */
    constructor({ startTime, endTime, width }) {
      this.startTime = startTime;
      this.endTime = endTime;
      this.width = width;
    }
  
    /**
     * Converts a time value to an x-coordinate.
     *
     * @param {number} time - Time value in seconds.
     * @returns {number} x-coordinate in pixels.
     */
    timeToX(time) {
      const totalDuration = this.endTime - this.startTime;
      const relativeTime = time - this.startTime;
      return (relativeTime / totalDuration) * this.width;
    }
  
    /**
     * Generates tick marks for the time axis.
     *
     * @param {number} tickCount - Number of ticks to generate.
     * @returns {Array<{ time: number, x: number }>}
     */
    generateTicks(tickCount = 10) {
      const ticks = [];
      const interval = (this.endTime - this.startTime) / tickCount;
      for (let i = 0; i <= tickCount; i++) {
        const tickTime = this.startTime + i * interval;
        ticks.push({ time: tickTime, x: this.timeToX(tickTime) });
      }
      return ticks;
    }
  }
  