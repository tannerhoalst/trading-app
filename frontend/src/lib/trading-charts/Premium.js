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
    
    // Candlestick renderer for premium
    this.candlestick = new Candlestick({
      upColor: options.upColor || '#651319',
      downColor: options.downColor || '#196513',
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
    return midY - (value / this.maxAbsPremium) * (this.visibleHeight / 2);
  }

  /**
   * Redraw the entire indicator
   */
  updatePixelMapFull() {
    if (!this.dynamicCtx || this.visibleHeight <= 0) return;
    
    const ordered = this.getOrderedData();
    if (ordered.length === 0) return;
    
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    const candleWidth = this.candlestick.options.width;
    const midY = this.getMidY();
    
    // Calculate max absolute value for scaling
    const rawValues = ordered.map(pt => Math.abs(pt[this.valueKey] || 0));
    this.maxAbsPremium = Math.max(...rawValues, 1);
    
    // Clear canvas
    this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
    
    // Draw candlesticks for each point
    for (let i = 0; i < ordered.length; i++) {
      const point = ordered[i];
      const value = point[this.valueKey] || 0;
      const x = i * columnWidth;
      const y = this.calculatePixelY(value);
      
      // Create a candle object based on premium direction
      let candle;
      if (value >= 0) {
        // Positive premium: candle extends down from midline
        candle = { open: midY, close: y, high: midY, low: y };
      } else {
        // Negative premium: candle extends up from midline
        candle = { open: midY, close: y, high: y, low: midY };
      }
      
      // Center the candle in its column
      const xCenter = x + candleWidth / 2;
      this.candlestick.render(this.dynamicCtx, xCenter, candle, y => y, candleWidth);
    }
    
    // Store last mapping
    const lastPoint = ordered[ordered.length - 1];
    const lastValue = lastPoint[this.valueKey] || 0;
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
    const value = point[this.valueKey] || 0;
    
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
   * Process data array for the updateData method
   */
  processDataArray(dataArray) {
    return dataArray.map(pt => {
      // Create a normalized point structure
      const newPoint = { time: pt.time };
      newPoint[this.valueKey] = pt[this.valueKey] ?? pt.raw ?? pt.premium?.raw ?? 0;
      return newPoint;
    });
  }
  
  /**
   * Override renderYAxis to show premium values
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Update range for premium values (multiply by 100 for percentage display)
    this.yAxis.updateRange(-this.maxAbsPremium * 100, this.maxAbsPremium * 100);
    
    // Get current premium value from last data point (multiply by 100 for percentage)
    if (this.size > 0) {
      const lastData = this.getData(this.size - 1);
      if (lastData) {
        const premiumValue = (lastData[this.valueKey] || 0) * 100; // Convert to percentage
        this.yAxis.setCurrentValue(premiumValue);
      }
    }
    
    // Render the axis with percentage formatting
    this.yAxis.render(ctx, x, y, width, height, {
      showGrid: false,
      showCurrentValue: true,
      gridWidth: 0,
      formatOptions: { isPercentage: true }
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
