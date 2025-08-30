// BaseIndicator.js
// A base class for chart indicators that use circular buffers and offscreen canvases

import { YAxis } from './YAxis.js';

export class BaseIndicator {
  /**
   * @param {Object} options 
   * @param {number} [options.maxDataPoints=10080] - Maximum number of data points (1 week of minute data)
   * @param {number} [options.padding=5] - Padding in pixels
   * @param {string} [options.lineColor='#FFFFFF'] - Default line color
   * @param {number} [options.lineWidth=1] - Default line width
   */
  constructor(options = {}) {
    // Data storage - circular buffer (pre-allocated for proper circular buffering)
    this.maxDataPoints = options.maxDataPoints || 10080;
    this.data = new Array(this.maxDataPoints);
    this.head = 0;
    this.size = 0;
    this.lastMapping = null;
    
    // Canvas dimensions - initialize to undefined to detect uninitialized state
    this.totalChartWidth = undefined;
    this.visibleWidth = undefined;
    this.visibleHeight = undefined;
    this.padding = options.padding !== undefined ? options.padding : 5;
    this.dpr = 1; // Initial value, will be updated
    this.dimensionsInitialized = false;
    
    // Y-axis
    this.rightMargin = options.rightMargin || 80; // Increased for better label visibility
    this.showYAxis = options.showYAxis === true; // Only show if explicitly enabled
    this.yAxis = null;
    if (this.showYAxis) {
      this.yAxis = new YAxis({
        width: this.rightMargin,
        currentPriceBoxColor: options.currentValueColor || '#4bffb5',
        backgroundColor: '#0E1013',
        fontSize: 10
      });
    }

    // Offscreen canvases - initialized later
    this.dynamicCanvas = null;
    this.dynamicCtx = null;
    this.backgroundCanvas = null;
    this.backgroundCtx = null;
    this.canvasesInitialized = false;
  }

  /**
   * Creates the offscreen canvases. Must be called on the client side.
   */
  initializeCanvases() {
    if (this.canvasesInitialized) return;
    
    // Don't set DPR here - use the one passed to updateDimensions
    this.dynamicCanvas = document.createElement('canvas');
    this.dynamicCtx = this.dynamicCanvas.getContext('2d');
    this.backgroundCanvas = document.createElement('canvas');
    this.backgroundCtx = this.backgroundCanvas.getContext('2d');
    
    // Disable image smoothing for crisp rendering
    this.dynamicCtx.imageSmoothingEnabled = false;
    this.backgroundCtx.imageSmoothingEnabled = false;
    
    this.canvasesInitialized = true;
  }

  /**
   * Get the data ordered from oldest to newest
   */
  getOrderedData() {
    const ordered = [];
    const start = this.size < this.maxDataPoints ? 0 : this.head;
    
    for (let i = 0; i < this.size; i++) {
      const index = (start + i) % this.maxDataPoints;
      if (this.data[index]) {
        ordered.push(this.data[index]);
      }
    }
    return ordered;
  }

  /**
   * Update the canvas dimensions
   * 
   * @param {number} totalChartWidth - Width of the entire chart in pixels
   * @param {number} visibleWidth - Width of the visible area in pixels
   * @param {number} visibleHeight - Height of the visible area in pixels
   * @param {number} dpr - Device pixel ratio
   */
  updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
    this.initializeCanvases(); // Ensure canvases are created
    this.totalChartWidth = totalChartWidth;
    this.visibleWidth = visibleWidth;
    this.visibleHeight = visibleHeight;
    this.dpr = dpr;
    this.dimensionsInitialized = true;

    // Make sure total width is at least twice the visible width for proper panning
    const minTotalWidth = Math.max(totalChartWidth, visibleWidth * 2);

    // Resize canvases to device pixels
    this.dynamicCanvas.width = minTotalWidth * dpr;
    this.dynamicCanvas.height = visibleHeight * dpr;
    // Don't use resetTransform as it can cause issues
    this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.dynamicCtx.imageSmoothingEnabled = false;

    this.backgroundCanvas.width = minTotalWidth * dpr;
    this.backgroundCanvas.height = visibleHeight * dpr;
    // Don't use resetTransform as it can cause issues
    this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.backgroundCtx.imageSmoothingEnabled = false;

    // Draw static background (like midlines)
    this.initializeStaticBackground();
    
    // Re-render if we have data OR if a redraw was queued
    if (this.size > 0 || this._needsFullRedraw) {
      this.updatePixelMapFull();
      this._needsFullRedraw = false;
    }
  }

  /**
   * Draw static background elements (like midlines)
   * Meant to be overridden by subclasses
   */
  initializeStaticBackground() {
    const ctx = this.backgroundCtx;
    // Use full width of canvas
    const fullWidth = this.backgroundCanvas.width / this.dpr;
    
    ctx.clearRect(0, 0, fullWidth, this.visibleHeight);
    ctx.save();
    ctx.beginPath();
    ctx.strokeStyle = 'rgba(255,255,255,0.7)';
    ctx.lineWidth = 1;
    ctx.setLineDash([1, 3]);
    const midY = this.visibleHeight / 2;
    ctx.moveTo(0, midY);
    ctx.lineTo(fullWidth, midY);
    ctx.stroke();
    ctx.restore();
  }

  /**
   * Shift the canvas left and draw a new point at the right edge
   * 
   * @param {Object} mapping - {x, y} coordinates of the new point
   */
  updatePixelMapNewPoint(mapping) {
    const columnWidth = this.totalChartWidth / this.maxDataPoints;
    
    // Shift existing content left
    this.dynamicCtx.drawImage(
      this.dynamicCanvas,
      columnWidth * this.dpr,
      0,
      (this.totalChartWidth - columnWidth) * this.dpr,
      this.visibleHeight * this.dpr,
      0,
      0,
      this.totalChartWidth - columnWidth,
      this.visibleHeight
    );
    
    // Clear the rightmost column
    this.dynamicCtx.clearRect(
      this.totalChartWidth - columnWidth,
      0,
      columnWidth,
      this.visibleHeight
    );
    
    // This method should be implemented by subclasses to draw their specific content
    this.drawNewPoint(mapping);
    this.lastMapping = mapping;
  }
  
  /**
   * Draw a new data point - to be implemented by subclasses
   */
  drawNewPoint(_mapping) {
    // Implement in subclass
  }
  
  /**
   * Ensure transform is set correctly for drawing operations
   */
  _ensureCanvasTransform(ctx) {
    if (!ctx) return;
    // Always set the transform to be safe
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.imageSmoothingEnabled = false;
  }
  
  /**
   * Redraw the entire indicator
   * Should be implemented by subclasses
   */
  updatePixelMapFull() {
    // Don't try to render if dimensions aren't set
    if (!this.dimensionsInitialized || !this.totalChartWidth || !this.visibleHeight || !this.dynamicCtx) {
      return;
    }
    // Ensure transforms before drawing
    this._ensureCanvasTransform(this.dynamicCtx);
    this._ensureCanvasTransform(this.backgroundCtx);
    // Implement in subclass
  }

  /**
   * Add a new data point to the circular buffer and update the visualization
   */
  addNewPoint(point) {
    if (!point || typeof point.time !== 'number') return;
    
    // Add to pre-allocated circular buffer
    if (this.size < this.maxDataPoints) {
      // Buffer not full yet, add at the next position
      this.data[this.size] = point;
      this.size++;
    } else {
      // Buffer is full, overwrite oldest data
      this.data[this.head] = point;
      this.head = (this.head + 1) % this.maxDataPoints;
    }

    // Process and draw the point - implemented by subclasses
    // Only if canvases are initialized AND dimensions are properly set
    if (this.canvasesInitialized && this.dynamicCtx && this.dimensionsInitialized) {
      this.processAndDrawNewPoint(point);
    } else {
      // Queue a full redraw for when dimensions are available
      this._needsFullRedraw = true;
    }
  }
  
  /**
   * Process a new point and draw it - to be implemented by subclasses
   */
  processAndDrawNewPoint(_point) {
    // Ensure transform is maintained when drawing
    if (this.dynamicCtx) {
      this.dynamicCtx.save();
      this.dynamicCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    }
    // Implement in subclass
  }

  /**
   * Update the last data point (for live updates)
   */
  updatePoint(point) {
    if (this.size === 0 || !point || typeof point.time !== 'number') return;
    
    const lastIndex = this.size < this.maxDataPoints
      ? this.size - 1
      : (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
    
    this.data[lastIndex] = point;
    
    // Subclasses can decide whether to do a partial update or full redraw
    this.updatePixelMapFull();
  }

  /**
   * Replace all data with a new dataset
   */
  updateData(dataArray = []) {
    if (!Array.isArray(dataArray)) return;
    
    const slice = dataArray.slice(-this.maxDataPoints);
    this.data = this.processDataArray(slice);
    this.size = this.data.length;
    this.head = 0;
    this.updatePixelMapFull();
  }
  
  /**
   * Process an array of data - to be implemented by subclasses if needed
   */
  processDataArray(dataArray) {
    return dataArray;
  }

  /**
   * Render the indicator to a destination canvas
   */
  render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset = 0) {
    // Initialize canvases if needed
    if (!this.canvasesInitialized) {
      this.initializeCanvases();
    }
    
    // Always render Y-axis background first to ensure full height coverage
    ctx.save();
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x + visibleWidth - this.rightMargin, y, this.rightMargin, visibleHeight);
    ctx.restore();
    
    // Fill the chart area background
    ctx.save();
    ctx.fillStyle = '#000';
    ctx.fillRect(x, y, visibleWidth - this.rightMargin, visibleHeight);
    
    // Draw the indicator content if we have data
    if (this.size > 0 && this.dynamicCanvas && this.dynamicCanvas.width > 0) {
      // Use panTimeOffset directly like the Chart does
      const sx = panTimeOffset * this.dpr;
      const sy = 0;
      const sw = (visibleWidth - this.rightMargin) * this.dpr; // Exclude Y-axis width
      const sh = visibleHeight * this.dpr;
      
      // Draw background (static elements)
      if (this.backgroundCanvas) {
        ctx.drawImage(this.backgroundCanvas, sx, sy, sw, sh, x, y, visibleWidth - this.rightMargin, visibleHeight);
      }
      
      // Draw dynamic content
      ctx.drawImage(this.dynamicCanvas, sx, sy, sw, sh, x, y, visibleWidth - this.rightMargin, visibleHeight);
    }
    
    ctx.restore();
    
    // Render Y-axis labels and current value on top of background
    if (this.showYAxis && this.yAxis) {
      this.renderYAxis(ctx, x + visibleWidth - this.rightMargin, y, this.rightMargin, visibleHeight);
    }
  }
  
  /**
   * Render the Y-axis - to be overridden by subclasses
   */
  renderYAxis(ctx, x, y, width, height) {
    // Subclasses should override this to provide their own Y-axis rendering
    if (this.yAxis) {
      this.yAxis.render(ctx, x, y, width, height, {
        showGrid: false,
        showCurrentValue: false,
        gridWidth: 0
      });
    }
  }
  
  /**
   * Dispose of resources and clean up memory
   */
  dispose() {
    // Clear canvas references to free memory
    if (this.dynamicCanvas) {
      this.dynamicCanvas.width = 0;
      this.dynamicCanvas.height = 0;
      this.dynamicCanvas = null;
      this.dynamicCtx = null;
    }
    if (this.backgroundCanvas) {
      this.backgroundCanvas.width = 0;
      this.backgroundCanvas.height = 0;
      this.backgroundCanvas = null;
      this.backgroundCtx = null;
    }
    
    // Clear data
    this.data = [];
    this.size = 0;
    this.head = 0;
    this.lastMapping = null;
    this.canvasesInitialized = false;
  }
} 