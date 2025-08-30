// TapeSpeed.js
import { BaseIndicator } from './BaseIndicator.js';
import { Line } from './Line.js';

export class TapeSpeed extends BaseIndicator {
  /**
   * @param {Object} options
   * @param {string} options.valueKey - The key for the tape speed value
   * @param {string} [options.lineColor='#fff'] - Line color
   * @param {number} [options.lineWidth=1] - Line width
   * @param {number} [options.maxDataPoints=10080] - Maximum data points in buffer
   */
  constructor(options = {}) {
    super(options);
    
    this.valueKey = options.valueKey || 'raw';
    this.lineRenderer = new Line({
      lineColor: options.lineColor || '#fff',
      lineWidth: options.lineWidth || 1
    });
    
    // For scaling
    this.maxValue = 1; // Initialize with a non-zero value to avoid division by zero
  }

  /**
   * Convert a raw value to a y-coordinate
   */
  calculatePixelY(value) {
    // Normalize from [0, maxValue] to [visibleHeight, 0]
    // Higher values = higher on the chart (lower y-coordinate)
    if (!this.visibleHeight || this.visibleHeight <= 0) return 0;
    if (this.maxValue <= 0) return this.visibleHeight / 2;
    
    const clamped = Math.max(0, Math.min(value, this.maxValue));
    return this.visibleHeight * (1 - clamped / this.maxValue);
  }

  /**
   * Redraw the entire indicator
   */
  updatePixelMapFull() {
    // Call parent implementation which checks dimensions
    super.updatePixelMapFull();
    
    // Extra safety check
    if (!this.dynamicCtx || !this.totalChartWidth || this.visibleHeight <= 0) return;
    
    const ordered = this.getOrderedData();
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Find maximum value for scaling
    const values = ordered.map(pt => pt[this.valueKey] || 0);
    this.maxValue = Math.max(...values, 1); // Ensure non-zero
    
    // Find the first non-zero value index for smooth start
    let firstNonZeroIndex = ordered.findIndex(pt => (pt[this.valueKey] || 0) > 0);
    if (firstNonZeroIndex === -1) firstNonZeroIndex = ordered.length;
    
    // Create point mappings
    const mappings = ordered.map((pt, i) => {
      let value = pt[this.valueKey] || 0;
      
      // For leading zeros, override the Y position directly to start from center
      if (value === 0 && i < firstNonZeroIndex && firstNonZeroIndex > 0) {
        const firstRealValue = ordered[firstNonZeroIndex]?.[this.valueKey] || 0;
        const firstRealY = this.calculatePixelY(firstRealValue);
        const centerY = this.visibleHeight / 2;
        
        // Linear interpolation from center Y to first real Y position
        const progress = (i + 1) / firstNonZeroIndex;
        const y = centerY + (firstRealY - centerY) * progress * 0.8;
        
        return {
          x: i * columnWidth,
          y: y  // Direct Y position, bypassing value calculation
        };
      }
      
      return {
        x: i * columnWidth,
        y: this.calculatePixelY(value)
      };
    });
    
    this.lastMapping = mappings[mappings.length - 1] || null;
    
    // Clear canvas
    this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
    
    // Draw line
    if (mappings.length > 0) {
      this.dynamicCtx.save();
      this.dynamicCtx.beginPath();
      this.dynamicCtx.moveTo(mappings[0].x, mappings[0].y);
      
      for (let i = 1; i < mappings.length; i++) {
        this.dynamicCtx.lineTo(mappings[i].x, mappings[i].y);
      }
      
      this.dynamicCtx.strokeStyle = this.lineRenderer.options.lineColor;
      this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth;
      this.dynamicCtx.stroke();
      this.dynamicCtx.restore();
    }
  }

  /**
   * Draw a new point on the canvas
   */
  drawNewPoint(mapping) {
    if (!this.lastMapping) {
      // First point - just draw a dot
      this.dynamicCtx.save();
      this.dynamicCtx.beginPath();
      this.dynamicCtx.arc(mapping.x, mapping.y, 1, 0, Math.PI * 2);
      this.dynamicCtx.fillStyle = this.lineRenderer.options.lineColor;
      this.dynamicCtx.fill();
      this.dynamicCtx.restore();
    } else {
      // Draw line from last point to new point
      this.dynamicCtx.save();
      this.dynamicCtx.beginPath();
      this.dynamicCtx.moveTo(this.lastMapping.x, this.lastMapping.y);
      this.dynamicCtx.lineTo(mapping.x, mapping.y);
      this.dynamicCtx.strokeStyle = this.lineRenderer.options.lineColor;
      this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth;
      this.dynamicCtx.stroke();
      this.dynamicCtx.restore();
    }
  }

  /**
   * Process a new data point and draw it
   */
  processAndDrawNewPoint(point) {
    // Extra safety check
    if (!this.totalChartWidth || !this.visibleHeight) return;
    
    const value = point[this.valueKey] || 0;
    
    // Check if we need to rescale
    if (value > this.maxValue) {
      // Update max and redraw everything
      this.maxValue = value;
      this.updatePixelMapFull();
      return;
    }
    
    // Calculate position for the new point
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    
    const mapping = {
      x,
      y: this.calculatePixelY(value)
    };
    
    if (this.size <= 1) {
      // First point - if it's zero and we have no history, place it at center for aesthetics
      if (value === 0 && this.size === 1) {
        // No historical data, first live point is 0 - start at 50% (center)
        mapping.y = this.calculatePixelY(this.maxValue * 0.5);
      }
      // First point - just draw it
      this.drawNewPoint(mapping);
      this.lastMapping = mapping;
    } else {
      // Normal case - shift and draw
      this.updatePixelMapNewPoint(mapping);
    }
  }
  
  /**
   * Override updatePoint to use optimized update
   */
  updatePoint(point) {
    if (this.size === 0 || !point || typeof point.time !== 'number') return;
    
    // Use our optimized update method
    this.updateLastPoint(point);
  }
  
  /**
   * Update just the last point without redrawing everything
   */
  updateLastPoint(point) {
    if (this.size === 0 || !point) return;
    
    const lastIndex = this.size < this.maxDataPoints
      ? this.size - 1
      : (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
    
    // Update the data
    this.data[lastIndex] = point;
    
    const value = point[this.valueKey] || 0;
    
    // Check if we need to rescale
    if (value > this.maxValue) {
      this.maxValue = value;
      this.updatePixelMapFull();
      return;
    }
    
    // Calculate position
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    const newY = this.calculatePixelY(value);
    
    // Clear the last line segment area
    if (this.lastMapping && this.size > 1) {
      // Get the second-to-last point for redrawing the line
      const prevIndex = this.size < this.maxDataPoints
        ? this.size - 2
        : (this.head + this.maxDataPoints - 2) % this.maxDataPoints;
      
      if (prevIndex >= 0) {
        const prevPoint = this.data[prevIndex];
        const prevValue = prevPoint[this.valueKey] || 0;
        const prevX = (this.size - 2) * columnWidth;
        const prevY = this.calculatePixelY(prevValue);
        
        // Clear a slightly wider area around the old line
        this.dynamicCtx.save();
        this.dynamicCtx.globalCompositeOperation = 'destination-out';
        this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth + 2;
        this.dynamicCtx.beginPath();
        this.dynamicCtx.moveTo(prevX, prevY);
        this.dynamicCtx.lineTo(x, this.lastMapping.y);
        this.dynamicCtx.stroke();
        this.dynamicCtx.restore();
        
        // Draw the new line segment
        this.dynamicCtx.save();
        this.dynamicCtx.strokeStyle = this.lineRenderer.options.lineColor;
        this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth;
        this.dynamicCtx.beginPath();
        this.dynamicCtx.moveTo(prevX, prevY);
        this.dynamicCtx.lineTo(x, newY);
        this.dynamicCtx.stroke();
        this.dynamicCtx.restore();
      }
    }
    
    // Update the last mapping
    this.lastMapping = { x, y: newY };
  }
  
  /**
   * Process data array for the updateData method
   */
  processDataArray(dataArray) {
    return dataArray.map(pt => {
      // If the point doesn't have the expected structure, create it
      if (pt[this.valueKey] === undefined) {
        const newPoint = { time: pt.time };
        newPoint[this.valueKey] = pt.raw || 0;
        return newPoint;
      }
      return pt;
    });
  }
  
  /**
   * Override renderYAxis to show tape speed values
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Update range based on current max value
    this.yAxis.updateRange(0, this.maxValue);
    
    // Get current value from last data point
    if (this.size > 0) {
      const lastData = this.getData(this.size - 1);
      if (lastData) {
        this.yAxis.setCurrentValue(lastData[this.valueKey] || 0);
      }
    }
    
    // Render the axis with integer formatting
    this.yAxis.render(ctx, x, y, width, height, {
      showGrid: false,
      showCurrentValue: true,
      gridWidth: 0,
      formatOptions: { isInteger: true }
    });
  }
  
  /**
   * Get data at specific index
   */
  getData(index) {
    if (index < 0 || index >= this.size) return null;
    
    if (this.size < this.maxDataPoints) {
      return this.data[index];
    } else {
      const actualIndex = (this.head + index) % this.maxDataPoints;
      return this.data[actualIndex];
    }
  }
} 