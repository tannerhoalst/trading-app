// PerpImbalance.js
import { BaseIndicator } from './BaseIndicator.js';
import { Line } from './Line.js';

export class PerpImbalance extends BaseIndicator {
  /**
   * @param {Object} options
   * @param {string} options.imbKey - The key for imbalance values
   * @param {string} [options.oiKey='oi'] - Key for open interest data
   * @param {string} [options.lineColor='#fff'] - Line color
   * @param {number} [options.lineWidth=1] - Line width
   */
  constructor(options = {}) {
    super(options);
    
    // Keys for data points
    this.imbKey = options.imbKey || 'imb';
    this.oiKey = options.oiKey || 'oi';
    this.oiActualKey = options.oiActualKey || 'oi_actual'; // Key for actual OI values (for y-axis)
    
    // Line renderer for open interest line
    this.lineRenderer = new Line({
      lineColor: options.lineColor || '#fff',
      lineWidth: options.lineWidth || 1
    });
    
    // For scaling
    this.maxAbsOI = 1; // Ensure non-zero initial value
  }

  /**
   * Map a value to pixel Y (for open interest)
   * @param {number} value - Open interest value (0 to 100)
   * @return {number} y-coordinate
   */
  calculatePixelY(value) {
    // Value ranges from 0 to 100
    // 0 = bottom of chart (visibleHeight)
    // 100 = top of chart (0)
    const normalizedValue = Math.max(0, Math.min(100, value)); // Clamp between 0 and 100
    return this.visibleHeight * (1 - normalizedValue / 100);
  }

  /**
   * Apply a parabolic transform to make small values more visible
   */
  parabolicTransform(x) {
    return x * x;
  }

  /**
   * Get color for imbalance background based on value
   */
  getRelativeColor(relative) {
    const clamped = Math.max(-1, Math.min(1, relative));
    const opacity = this.parabolicTransform(Math.abs(clamped));
    if (clamped > 0) {
      return `rgba(255, 0, 0, ${opacity})`; // Red for long bias
    } else if (clamped < 0) {
      return `rgba(0, 255, 255, ${opacity})`; // Teal for short bias
    }
    return 'rgba(0, 0, 0, 0)';
  }

  /**
   * Redraw the entire indicator
   */
  updatePixelMapFull() {
    // Call parent implementation which checks dimensions
    super.updatePixelMapFull();
    
    // Extra safety check
    if (!this.totalChartWidth || !this.visibleHeight) return;
    
    const ordered = this.getOrderedData();
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Clear canvas
    this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);

    // 1. Fill background based on perp imbalance
    ordered.forEach((pt, i) => {
      const imb = pt[this.imbKey] || 0;
      const color = this.getRelativeColor(imb);
      const x = i * columnWidth;
      this.dynamicCtx.fillStyle = color;
      this.dynamicCtx.fillRect(x, 0, columnWidth, this.visibleHeight);
    });

    // 2. No scaling needed - values are already 0-100 from backend

    // 3. Build line mappings for open interest
    const mappings = ordered.map((pt, i) => ({
      x: i * columnWidth,
      y: this.calculatePixelY(pt[this.oiKey] || 0)
    }));

    this.lastMapping = mappings[mappings.length - 1] || null;
    
    // 4. Draw the OI line
    if (mappings.length > 0) {
      this.dynamicCtx.save();
      this.dynamicCtx.strokeStyle = this.lineRenderer.options.lineColor || '#ffffff';
      this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth || 2;
      this.dynamicCtx.beginPath();
      this.dynamicCtx.moveTo(mappings[0].x, mappings[0].y);
      for (let i = 1; i < mappings.length; i++) {
        this.dynamicCtx.lineTo(mappings[i].x, mappings[i].y);
      }
      this.dynamicCtx.stroke();
      this.dynamicCtx.restore();
    }
  }

  /**
   * Draw a new point on the canvas
   */
  drawNewPoint(mapping) {
    // Draw line from last point to new point
    if (this.lastMapping) {
      this.dynamicCtx.save();
      this.dynamicCtx.beginPath();
      this.dynamicCtx.moveTo(this.lastMapping.x, this.lastMapping.y);
      this.dynamicCtx.lineTo(mapping.x, mapping.y);
      this.dynamicCtx.strokeStyle = this.lineRenderer.options.lineColor;
      this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth;
      this.dynamicCtx.stroke();
      this.dynamicCtx.restore();
    } else {
      // Just draw a point if there's no previous point
      this.dynamicCtx.save();
      this.dynamicCtx.beginPath();
      this.dynamicCtx.arc(mapping.x, mapping.y, 1, 0, Math.PI * 2);
      this.dynamicCtx.fillStyle = this.lineRenderer.options.lineColor;
      this.dynamicCtx.fill();
      this.dynamicCtx.restore();
    }
  }

  /**
   * Process a new data point and draw it
   */
  processAndDrawNewPoint(point) {
    // Extra safety check
    if (!this.totalChartWidth || !this.visibleHeight) return;
    
    const imb = point[this.imbKey] || 0;
    const oi = point[this.oiKey] || 0;
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Values are already normalized 0-100 from backend, no local rescaling needed
    
    // Fill background color for imbalance
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    
    // Clear and fill new column background
    this.dynamicCtx.clearRect(
      x,
      0,
      columnWidth,
      this.visibleHeight
    );
    const color = this.getRelativeColor(imb);
    this.dynamicCtx.fillStyle = color;
    this.dynamicCtx.fillRect(
      x,
      0,
      columnWidth,
      this.visibleHeight
    );
    
    // Draw OI line point
    const y = this.calculatePixelY(oi);
    const mapping = { x, y };
    
    if (this.size <= 1) {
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
    
    // Only redraw the last column and line segment
    const imb = point[this.imbKey] || 0;
    const oi = point[this.oiKey] || 0;
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Calculate x position for last column
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    
    // Clear and redraw the last column background
    this.dynamicCtx.clearRect(x, 0, columnWidth, this.visibleHeight);
    const color = this.getRelativeColor(imb);
    this.dynamicCtx.fillStyle = color;
    this.dynamicCtx.fillRect(x, 0, columnWidth, this.visibleHeight);
    
    // Calculate new y position
    const newY = this.calculatePixelY(oi);
    
    // If we have a previous point, clear the old line segment and draw new one
    if (this.lastMapping && this.size > 1) {
      // Get the second-to-last point for redrawing the line
      const prevIndex = this.size < this.maxDataPoints
        ? this.size - 2
        : (this.head + this.maxDataPoints - 2) % this.maxDataPoints;
      
      if (prevIndex >= 0) {
        const prevPoint = this.data[prevIndex];
        const prevOI = prevPoint[this.oiKey] || 0;
        const prevX = (this.size - 2) * columnWidth;
        const prevY = this.calculatePixelY(prevOI);
        
        // Clear a slightly wider area around the line to ensure clean redraw
        this.dynamicCtx.save();
        this.dynamicCtx.globalCompositeOperation = 'destination-out';
        this.dynamicCtx.lineWidth = this.lineRenderer.options.lineWidth + 2;
        this.dynamicCtx.beginPath();
        this.dynamicCtx.moveTo(prevX, prevY);
        this.dynamicCtx.lineTo(x, this.lastMapping.y);
        this.dynamicCtx.stroke();
        this.dynamicCtx.restore();
        
        // Redraw the background for the cleared area
        this.dynamicCtx.fillStyle = color;
        this.dynamicCtx.fillRect(x, 0, columnWidth, this.visibleHeight);
        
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
      // Create a normalized point structure
      return {
        time: pt.time,
        [this.imbKey]: pt[this.imbKey] ?? pt.imb ?? 0,
        [this.oiKey]: pt[this.oiKey] ?? pt.oi ?? 0,
        [this.oiActualKey]: pt[this.oiActualKey] ?? pt.oi_actual ?? pt[this.oiKey] ?? 0
      };
    });
  }
  
  /**
   * Override renderYAxis to show imbalance/OI values
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Get actual OI values for display
    let minActualOI = 0;
    let maxActualOI = 100000; // Default max
    let currentActualOI = 0;
    let currentRelativeOI = 50; // Default to middle
    
    if (this.size > 0) {
      const ordered = this.getOrderedData();
      
      // Get all actual OI values
      const actualValues = ordered
        .map(pt => pt[this.oiActualKey] || 0)
        .filter(v => v > 0); // Filter out zeros
      
      if (actualValues.length > 0) {
        minActualOI = Math.min(...actualValues);
        maxActualOI = Math.max(...actualValues);
        
        // Add some padding to the range
        const range = maxActualOI - minActualOI;
        if (range < 1000) {
          // If range is very small, add padding
          minActualOI -= 1000;
          maxActualOI += 1000;
        }
      }
      
      // Get current values from last data point
      const lastData = this.getData(this.size - 1);
      if (lastData) {
        currentActualOI = lastData[this.oiActualKey] || 0;
        currentRelativeOI = lastData[this.oiKey] || 50;
      }
    }
    
    // Set the range to actual OI values for display
    this.yAxis.updateRange(minActualOI, maxActualOI);
    
    // Override the valueToY function to properly position the current value box
    const originalValueToY = this.yAxis.valueToY.bind(this.yAxis);
    this.yAxis.valueToY = (value, yOffset = 0) => {
      // For the current value box, use relative position
      if (value === currentActualOI && currentActualOI > 0) {
        // Map relative value (0-100) to pixel position
        return yOffset + this.visibleHeight * (1 - currentRelativeOI / 100);
      }
      // For tick marks, use normal distribution
      return originalValueToY(value, yOffset);
    };
    
    // Set the actual OI value to display
    this.yAxis.setCurrentValue(currentActualOI);
    
    // Render the axis with standard number formatting
    this.yAxis.render(ctx, x, y, width, height, {
      showGrid: false,
      showCurrentValue: true,
      gridWidth: 0,
      formatOptions: { forceDecimals: 0 } // No decimals for 0-100 range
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