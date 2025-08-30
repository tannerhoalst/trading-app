// Premium.js
import { BaseIndicator } from './BaseIndicator.js';
import { Candlestick } from './Candlestick.js';
import { Line } from './Line.js';

export class Premium extends BaseIndicator {
  /**
   * @param {Object} options
   * @param {string} options.valueKey - The key to access the premium value in data points
   * @param {string} [options.upColor='#651319'] - Color for positive premium
   * @param {string} [options.downColor='#196513'] - Color for negative premium
   * @param {number} [options.candleWidth=1] - Width of candlestick
   */
  constructor(options = {}) {
    super(options);
    
    // Key for data point values
    this.valueKey = options.valueKey || 'raw';
    this.actualPremiumKey = options.actualPremiumKey || 'premium_actual'; // Key for actual premium values (for y-axis)
    
    // Candlestick renderer for premium
    this.candlestick = new Candlestick({
      upColor: options.upColor || '#651319',  // Red 
      downColor: options.downColor || '#196513',  // Green
      borderUpColor: options.borderUpColor || '#651319',
      borderDownColor: options.borderDownColor || '#196513',
      wickUpColor: options.wickUpColor || '#651319',
      wickDownColor: options.wickDownColor || '#196513',
      width: options.candleWidth || 1,
      gap: options.gap !== undefined ? options.gap : 0
    });
    
    // For scaling
    this.maxAbsPremium = 1;
  }

  /**
   * Get the middle Y coordinate
   */
  getMidY() {
    return (this.visibleHeight || 100) / 2;
  }
  
  /**
   * Convert a value to Y coordinate
   */
  calculatePixelY(value) {
    if (!this.visibleHeight || this.visibleHeight <= 0) return 0;
    if (!this.maxAbsPremium || this.maxAbsPremium <= 0) this.maxAbsPremium = 1;
    
    const midY = this.getMidY();
    // Scale so that the range is symmetric around 0 (which represents premium = 1.0)
    // Height should be 2x the max absolute difference from 0
    return midY - (value / this.maxAbsPremium) * (this.visibleHeight / 2);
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
    if (ordered.length === 0) return;
    
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const candleWidth = this.candlestick.options.width;
    const midY = this.getMidY();
    
    // Calculate max absolute value for scaling using actual premium values (deviation from 1.0)
    const actualPremiumValues = ordered.map(pt => Math.abs((pt[this.actualPremiumKey] || 1.0) - 1.0));
    this.maxAbsPremium = Math.max(...actualPremiumValues, 0.001);
    
    
    // Clear canvas
    this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
    
    // Draw candlesticks for each point
    for (let i = 0; i < ordered.length; i++) {
      const point = ordered[i];
      // Use actual premium value (deviation from 1.0) for rendering
      const actualPremium = point[this.actualPremiumKey] || 1.0;
      const value = actualPremium - 1.0; // Convert to deviation from 1.0
      const x = i * columnWidth;
      const y = this.calculatePixelY(value);
      
      // Create a candle object based on premium direction
      // Note: We swap open/close to get the right colors
      let candle;
      if (value >= 0) {
        // Positive premium (above midline): should be red
        // Set close > open to trigger "up" color (which we set to red)
        candle = { open: y, close: midY, high: midY, low: y };
      } else {
        // Negative premium (below midline): should be green  
        // Set close < open to trigger "down" color (which we set to green)
        candle = { open: y, close: midY, high: y, low: midY };
      }
      
      // Center the candle in its column
      const xCenter = x + candleWidth / 2;
      this.candlestick.render(this.dynamicCtx, xCenter, candle, y => y, candleWidth);
    }
    
    // Store last mapping
    const lastPoint = ordered[ordered.length - 1];
    const lastActualPremium = lastPoint[this.actualPremiumKey] || 1.0;
    const lastValue = lastActualPremium - 1.0; // Convert to deviation from 1.0
    const lastY = this.calculatePixelY(lastValue);
    
    this.lastMapping = {
      x: (ordered.length - 1) * columnWidth,
      y: lastY,
      value: lastValue
    };
  }

  /**
   * Draw a new point on the canvas
   */
  drawNewPoint(mapping) {
    const candleWidth = this.candlestick.options.width;
    const midY = this.getMidY();
    
    // Create candle based on value
    let candle;
    if (mapping.value >= 0) {
      candle = { open: midY, close: mapping.y, high: midY, low: mapping.y };
    } else {
      candle = { open: midY, close: mapping.y, high: mapping.y, low: midY };
    }
    
    // Render the candle
    const xCenter = mapping.x + candleWidth / 2;
    this.candlestick.render(this.dynamicCtx, xCenter, candle, y => y, candleWidth);
  }

  /**
   * Process a new data point and draw it
   */
  processAndDrawNewPoint(point) {
    // Extra safety check
    if (!this.totalChartWidth || !this.visibleHeight) return;
    
    // Use actual premium value (deviation from 1.0) for rendering
    const actualPremium = point[this.actualPremiumKey] || 1.0;
    const value = actualPremium - 1.0; // Convert to deviation from 1.0
    
    // Check if we need to rescale
    if (Math.abs(value) > this.maxAbsPremium) {
      this.maxAbsPremium = Math.abs(value);
      this.updatePixelMapFull();
      return;
    }
    
    // Calculate position for the new point
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    
    const y = this.calculatePixelY(value);
    const mapping = { x, y, value };
    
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
    
    // Use actual premium value (deviation from 1.0) for rendering
    const actualPremium = point[this.actualPremiumKey] || 1.0;
    const value = actualPremium - 1.0;
    
    // Check if we need to rescale
    if (Math.abs(value) > this.maxAbsPremium) {
      this.maxAbsPremium = Math.abs(value);
      this.updatePixelMapFull();
      return;
    }
    
    // Calculate position
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const candleWidth = this.candlestick.options.width;
    const x = this.size < this.maxDataPoints 
      ? (this.size - 1) * columnWidth
      : this.totalChartWidth - columnWidth;
    const y = this.calculatePixelY(value);
    const midY = this.getMidY();
    
    // Clear the last candle area (slightly wider to ensure clean redraw)
    this.dynamicCtx.clearRect(
      x - 1,
      0,
      columnWidth + 2,
      this.visibleHeight
    );
    
    // Draw the new candle
    let candle;
    if (value >= 0) {
      candle = { open: y, close: midY, high: midY, low: y };
    } else {
      candle = { open: y, close: midY, high: y, low: midY };
    }
    
    const xCenter = x + candleWidth / 2;
    this.candlestick.render(this.dynamicCtx, xCenter, candle, y => y, candleWidth);
    
    // Update the last mapping
    this.lastMapping = { x, y, value };
  }
  
  /**
   * Process data array for the updateData method
   */
  processDataArray(dataArray) {
    return dataArray.map(pt => {
      // Create a normalized point structure
      const newPoint = { time: pt.time };
      newPoint[this.valueKey] = pt[this.valueKey] ?? pt.raw ?? pt.premium?.raw ?? 0;
      newPoint[this.actualPremiumKey] = pt[this.actualPremiumKey] ?? pt.premium_actual ?? pt.premium?.premium ?? (newPoint[this.valueKey] * 100);
      return newPoint;
    });
  }
  
  /**
   * Override renderYAxis to show premium values
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Get the actual premium value for display
    let currentActualPremium = 1.0;
    
    if (this.size > 0) {
      // Get current values from last data point
      const lastData = this.getData(this.size - 1);
      if (lastData) {
        // The actual premium is already the ratio (e.g., 0.999, 1.001)
        currentActualPremium = lastData[this.actualPremiumKey] || 1.0;
      }
      
      // The Y-axis should show a symmetric range around 1.0 based on maxAbsPremium
      // Since the visual representation is symmetric around the midline
      const displayMin = 1.0 - this.maxAbsPremium;
      const displayMax = 1.0 + this.maxAbsPremium;
      
      // Update the Y-axis range for labels
      this.yAxis.updateRange(displayMin, displayMax);
    } else {
      // Default range if no data
      this.yAxis.updateRange(0.999, 1.001);
    }
    
    // Override the valueToY function to properly position based on relative values
    this.yAxis.valueToY = (value, yOffset = 0) => {
      // Convert the actual premium value (e.g., 1.00123) to deviation from 1.0
      const deviation = value - 1.0;
      const midY = this.visibleHeight / 2;
      // Map to pixel position based on our scaling (negative deviation goes up, positive goes down)
      return yOffset + midY - (deviation / this.maxAbsPremium) * midY;
    };
    
    // Set the current premium value to display
    this.yAxis.setCurrentValue(currentActualPremium);
    
    // Render the axis with custom decimal formatting
    this.yAxis.render(ctx, x, y, width, height, {
      showGrid: false,
      showCurrentValue: true,
      gridWidth: 0,
      formatOptions: { forceDecimals: 6 } // Show full precision for decimal values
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
