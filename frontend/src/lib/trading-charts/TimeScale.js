// TimeScale.js
// Manages time-to-pixel coordinate mapping for the chart
// Similar to how TradingView and professional charting libraries handle it

export class TimeScale {
  constructor(options = {}) {
    // Chart dimensions
    this.width = options.width || 0;
    this.rightMargin = options.rightMargin || 80;
    
    // Data array reference (shared with Chart)
    this.data = [];
    
    // Visible range (indices into data array)
    this.visibleStartIndex = 0;
    this.visibleEndIndex = 0;
    
    // Time range (timestamps)
    this.timeRange = {
      start: null,
      end: null
    };
    
    // Bar spacing configuration
    this.minBarWidth = 1;
    this.maxBarWidth = 80;
    this.barSpacingRatio = options.barSpacingRatio || 0.2; // 20% spacing between bars
    
    // Pan offset in pixels
    this.panOffset = 0;
    
    // Zoom level (1.0 = default, >1 = zoomed in, <1 = zoomed out)
    this.zoomLevel = 1.0;
    
    // Number of bars to show by default
    this.defaultVisibleBars = options.defaultVisibleBars || 200;
    
    // Cache for performance
    this._barWidth = null;
    this._barSpacing = null;
    this._visibleBarCount = null;
    this._lastUpdateFrame = null;
  }
  
  /**
   * Set the data array reference
   */
  setData(data) {
    this.data = data;
    this.updateVisibleRange();
  }
  
  /**
   * Update chart dimensions
   */
  updateDimensions(width, rightMargin) {
    this.width = width;
    this.rightMargin = rightMargin || this.rightMargin;
    this.invalidateCache();
  }
  
  /**
   * Update the visible range based on pan offset and zoom
   */
  updateVisibleRange() {
    if (this.data.length === 0) {
      this.visibleStartIndex = 0;
      this.visibleEndIndex = 0;
      this.timeRange.start = null;
      this.timeRange.end = null;
      return;
    }
    
    const visibleBars = this.getVisibleBarCount();
    
    // Calculate visible indices based on pan offset
    // Pan offset is in pixels, convert to bars
    const panOffsetInBars = Math.floor(this.panOffset / this.getBarTotalWidth());
    
    // Calculate the rightmost visible bar index (accounting for pan)
    const rightmostBar = this.data.length - 1 - panOffsetInBars;
    
    // Calculate start and end indices
    this.visibleEndIndex = rightmostBar;
    this.visibleStartIndex = rightmostBar - visibleBars + 1;
    
    // Clamp to valid data range for actual data access
    // But keep the original indices for proper spacing
    const clampedStart = Math.max(0, this.visibleStartIndex);
    const clampedEnd = Math.min(this.data.length - 1, this.visibleEndIndex);
    
    // Update time range
    if (clampedStart <= clampedEnd && clampedStart < this.data.length && clampedEnd >= 0) {
      this.timeRange.start = this.data[clampedStart]?.time || null;
      this.timeRange.end = this.data[clampedEnd]?.time || null;
    } else {
      this.timeRange.start = null;
      this.timeRange.end = null;
    }
    
    this.invalidateCache();
  }
  
  /**
   * Get the number of visible bars based on zoom level
   */
  getVisibleBarCount() {
    if (this._visibleBarCount !== null) {
      return this._visibleBarCount;
    }
    
    // Calculate based on zoom level
    const baseCount = this.defaultVisibleBars / this.zoomLevel;
    
    // Clamp to reasonable limits
    const minBars = 10;
    const maxBars = Math.min(this.data.length, 5000);
    
    this._visibleBarCount = Math.floor(Math.max(minBars, Math.min(maxBars, baseCount)));
    return this._visibleBarCount;
  }
  
  /**
   * Calculate bar width based on visible bars and available space
   */
  getBarWidth() {
    if (this._barWidth !== null) {
      return this._barWidth;
    }
    
    const availableWidth = this.width - this.rightMargin;
    const visibleBars = this.getVisibleBarCount();
    
    if (visibleBars === 0) {
      this._barWidth = this.minBarWidth;
      return this._barWidth;
    }
    
    // Calculate total width per bar (including spacing)
    const totalWidthPerBar = availableWidth / visibleBars;
    
    // Calculate actual bar width (excluding spacing)
    const barWidth = totalWidthPerBar * (1 - this.barSpacingRatio);
    
    // Clamp to min/max
    this._barWidth = Math.max(this.minBarWidth, Math.min(this.maxBarWidth, barWidth));
    return this._barWidth;
  }
  
  /**
   * Get spacing between bars
   */
  getBarSpacing() {
    if (this._barSpacing !== null) {
      return this._barSpacing;
    }
    
    const barWidth = this.getBarWidth();
    this._barSpacing = barWidth * (this.barSpacingRatio / (1 - this.barSpacingRatio));
    return this._barSpacing;
  }
  
  /**
   * Get total width of a bar including spacing
   */
  getBarTotalWidth() {
    return this.getBarWidth() + this.getBarSpacing();
  }
  
  /**
   * Convert a data index to X pixel coordinate
   */
  indexToX(index) {
    // Allow rendering of positions even for indices outside data range
    // This enables smooth panning beyond data boundaries
    const barTotalWidth = this.getBarTotalWidth();
    const relativeIndex = index - this.visibleStartIndex;
    
    // Calculate X position
    const x = relativeIndex * barTotalWidth + this.panOffset;
    
    // Return center of the bar
    return x + this.getBarWidth() / 2;
  }
  
  /**
   * Convert a timestamp to X pixel coordinate
   */
  timeToX(timestamp) {
    if (!timestamp || this.data.length === 0) {
      return null;
    }
    
    // Find the index of the data point with this timestamp
    // Using binary search for performance with large datasets
    let index = this.findIndexByTime(timestamp);
    
    if (index === -1) {
      // If exact timestamp not found, interpolate
      index = this.interpolateIndex(timestamp);
    }
    
    return this.indexToX(index);
  }
  
  /**
   * Convert X pixel coordinate to data index
   */
  xToIndex(x) {
    const barTotalWidth = this.getBarTotalWidth();
    const relativeX = x - this.panOffset;
    const relativeIndex = Math.floor(relativeX / barTotalWidth);
    const index = this.visibleStartIndex + relativeIndex;
    
    // Clamp to valid range
    return Math.max(0, Math.min(this.data.length - 1, index));
  }
  
  /**
   * Convert X pixel coordinate to timestamp
   */
  xToTime(x) {
    const index = this.xToIndex(x);
    return this.data[index]?.time || null;
  }
  
  /**
   * Find data index by timestamp using binary search
   */
  findIndexByTime(timestamp) {
    let left = 0;
    let right = this.data.length - 1;
    
    while (left <= right) {
      const mid = Math.floor((left + right) / 2);
      const midTime = this.data[mid]?.time;
      
      if (midTime === timestamp) {
        return mid;
      }
      
      if (midTime < timestamp) {
        left = mid + 1;
      } else {
        right = mid - 1;
      }
    }
    
    return -1; // Not found
  }
  
  /**
   * Interpolate index for a timestamp between data points
   */
  interpolateIndex(timestamp) {
    if (this.data.length === 0) return 0;
    if (timestamp <= this.data[0].time) return 0;
    if (timestamp >= this.data[this.data.length - 1].time) return this.data.length - 1;
    
    // Find surrounding indices
    for (let i = 0; i < this.data.length - 1; i++) {
      if (this.data[i].time <= timestamp && timestamp < this.data[i + 1].time) {
        // Linear interpolation
        const t1 = this.data[i].time;
        const t2 = this.data[i + 1].time;
        const ratio = (timestamp - t1) / (t2 - t1);
        return i + ratio;
      }
    }
    
    return this.data.length - 1;
  }
  
  /**
   * Pan the chart by a number of pixels
   */
  pan(deltaX) {
    this.panOffset += deltaX;
    
    // Allow panning with some padding on both sides
    const totalBars = this.data.length;
    const barWidth = this.getBarTotalWidth();
    
    // Allow scrolling past the data on both sides (50% of screen width as padding)
    const padding = this.width * 0.5;
    const minPan = -((totalBars - 1) * barWidth) - padding; // Can pan left past all data
    const maxPan = padding; // Can pan right past the most recent data
    
    this.panOffset = Math.max(minPan, Math.min(maxPan, this.panOffset));
    
    this.updateVisibleRange();
  }
  
  /**
   * Zoom the chart
   * @param {number} factor - Zoom factor (>1 to zoom in, <1 to zoom out)
   * @param {number} centerX - X coordinate to zoom around (optional)
   */
  zoom(factor, centerX = null) {
    const oldZoom = this.zoomLevel;
    this.zoomLevel *= factor;
    
    // Limit zoom levels
    const minZoom = 0.1;
    const maxZoom = 10;
    this.zoomLevel = Math.max(minZoom, Math.min(maxZoom, this.zoomLevel));
    
    // Adjust pan to keep the same point under the cursor
    if (centerX !== null && oldZoom !== this.zoomLevel) {
      const oldIndex = this.xToIndex(centerX);
      this.invalidateCache();
      const newX = this.indexToX(oldIndex);
      if (newX !== null) {
        this.panOffset += centerX - newX;
      }
    }
    
    this.updateVisibleRange();
  }
  
  /**
   * Reset zoom and pan to default
   */
  reset() {
    this.zoomLevel = 1.0;
    this.panOffset = 0;
    this.updateVisibleRange();
  }
  
  /**
   * Get the visible data range
   */
  getVisibleData() {
    if (this.data.length === 0) {
      return {
        data: [],
        startIndex: 0,
        endIndex: 0
      };
    }
    
    // Add some buffer for smooth scrolling
    const bufferBars = 10;
    const startIdx = Math.max(0, this.visibleStartIndex - bufferBars);
    const endIdx = Math.min(this.data.length - 1, this.visibleEndIndex + bufferBars);
    
    return {
      data: this.data.slice(startIdx, endIdx + 1),
      startIndex: startIdx,
      endIndex: endIdx
    };
  }
  
  /**
   * Invalidate cached values
   */
  invalidateCache() {
    this._barWidth = null;
    this._barSpacing = null;
    this._visibleBarCount = null;
  }
  
  /**
   * Check if a data point is visible
   */
  isIndexVisible(index) {
    return index >= this.visibleStartIndex && index <= this.visibleEndIndex;
  }
  
  /**
   * Check if a timestamp is visible
   */
  isTimeVisible(timestamp) {
    if (!this.timeRange.start || !this.timeRange.end) return false;
    return timestamp >= this.timeRange.start && timestamp <= this.timeRange.end;
  }
}