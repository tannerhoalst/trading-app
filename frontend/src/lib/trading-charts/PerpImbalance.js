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
    
    // Line renderer for open interest line
    this.lineRenderer = new Line({
      lineColor: options.lineColor || '#fff',
      lineWidth: options.lineWidth || 1
    });
    
    // For scaling
    this.maxAbsOI = 1; // Ensure non-zero initial value
  }

  /**
   * Map a value to pixel Y around center (for open interest)
   * @param {number} value - Open interest value
   * @return {number} y-coordinate
   */
  calculatePixelY(value) {
    const midY = this.visibleHeight / 2;
    return midY - (value / this.maxAbsOI) * midY;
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

    // 2. Calculate scaling factor for OI line
    const valuesOI = ordered.map(pt => pt[this.oiKey] || 0);
    this.maxAbsOI = Math.max(...valuesOI.map(v => Math.abs(v)), 1);

    // 3. Build line mappings for open interest
    const mappings = ordered.map((pt, i) => ({
      x: i * columnWidth,
      y: this.calculatePixelY(pt[this.oiKey] || 0)
    }));

    this.lastMapping = mappings[mappings.length - 1] || null;
    
    // 4. Draw the OI line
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
    const imb = point[this.imbKey] || 0;
    const oi = point[this.oiKey] || 0;
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Check if we need to rescale
    if (Math.abs(oi) > this.maxAbsOI) {
      this.maxAbsOI = Math.abs(oi);
      this.updatePixelMapFull();
      return;
    }
    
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
   * Process data array for the updateData method
   */
  processDataArray(dataArray) {
    return dataArray.map(pt => {
      // Create a normalized point structure
      return {
        time: pt.time,
        [this.imbKey]: pt[this.imbKey] ?? pt.imb ?? 0,
        [this.oiKey]: pt[this.oiKey] ?? pt.oi ?? 0
      };
    });
  }
  
  /**
   * Override renderYAxis to show imbalance/OI values
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Update range for OI values (-maxAbsOI to +maxAbsOI)
    this.yAxis.updateRange(-this.maxAbsOI, this.maxAbsOI);
    
    // Get current OI value from last data point
    if (this.size > 0) {
      const lastData = this.getData(this.size - 1);
      if (lastData) {
        this.yAxis.setCurrentValue(lastData[this.oiKey] || 0);
      }
    }
    
    // Render the axis with standard number formatting
    this.yAxis.render(ctx, x, y, width, height, {
      showGrid: false,
      showCurrentValue: true,
      gridWidth: 0,
      formatOptions: { forceDecimals: 2 }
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