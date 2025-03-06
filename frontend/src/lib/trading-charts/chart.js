// chart.js

import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
// (Assuming Line and Histogram are used elsewhere.)

/**
 * Simple debounce function.
 * @param {Function} func - Function to debounce.
 * @param {number} delay - Delay in milliseconds.
 * @returns {Function}
 */
function debounce(func, delay) {
  let timeoutId;
  return function (...args) {
    clearTimeout(timeoutId);
    timeoutId = setTimeout(() => func.apply(this, args), delay);
  };
}

export class Chart {
  /**
   * @param {HTMLCanvasElement} canvas - The canvas element to render the chart.
   * @param {Object} config - Configuration options.
   * @param {Array} config.data - Array of candlestick data objects (each with { time, open, high, low, close }).
   * @param {Object} config.candleOptions - Options for candlestick styling.
   * @param {number} [config.rightMargin=40] - Space reserved on the right for the price axis.
   */
  constructor(canvas, config = {}) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    // Get device pixel ratio for high-DPI (bitmap) rendering.
    this.dpr = window.devicePixelRatio || 1;
    this.rightMargin = config.rightMargin || 40;

    // Set up the canvas for high-resolution rendering.
    this.resizeCanvas();

    // Data (assumed sorted by time in seconds).
    this.data = (config.data || []).sort((a, b) => a.time - b.time);
    // Our setData method is defined below.
    this.candleRenderer = new Candlestick(config.candleOptions);

    // We still use the scaling engine for mapping prices (y-axis).
    this.scalingEngine = null;

    // Pan offsets for panning the drawn chart.
    this.panTimeOffset = 0;  // Horizontal offset (unused in new x layout)
    this.panPriceOffset = 0; // Vertical offset.

    // Variables to track dragging state.
    this.isDragging = false;
    this.dragStartX = 0;
    this.dragStartY = 0;
    this.initialPanTimeOffset = 0;
    this.initialPanPriceOffset = 0;

    // Initialize axes and render if we have data.
    if (this.data.length) {
      this.updateAxes();
      this.render();
    }

    // Set up mouse event listeners for panning.
    this.canvas.addEventListener('mousedown', this.onMouseDown.bind(this));
    this.canvas.addEventListener('mousemove', this.onMouseMove.bind(this));
    this.canvas.addEventListener('mouseup', this.onMouseUp.bind(this));
    this.canvas.addEventListener('mouseleave', this.onMouseUp.bind(this));

    // Debounced resize handler.
    window.addEventListener('resize', debounce(() => this.handleResize(), 100));
  }

  /**
   * Sets new data and re-renders the chart.
   * Called by external code (for example, in Svelte) as chartInstance.setData(data)
   * @param {Array} data - Array of new candlestick data objects.
   */
  setData(data) {
    this.data = data.sort((a, b) => a.time - b.time);
    this.updateAxes();
    this.render();
  }

  /**
   * Resizes the canvas for high-DPI (bitmap) rendering.
   */
  resizeCanvas() {
    // Use the canvas's clientWidth/clientHeight as CSS pixels.
    this.width = this.canvas.clientWidth;
    this.height = this.canvas.clientHeight;
    // Set the internal canvas dimensions to account for the device pixel ratio.
    this.canvas.width = this.width * this.dpr;
    this.canvas.height = this.height * this.dpr;
    // Set the transform so that drawing operations use CSS pixel coordinates.
    this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    // Disable image smoothing for crisp rendering.
    this.ctx.imageSmoothingEnabled = false;
  }

  /**
   * Computes visible time and price ranges and updates the scaling engine.
   * (We use this only for mapping prices to y coordinates.)
   */
  updateAxes() {
    // Compute full price ranges from all data.
    let fullMinPrice = Infinity;
    let fullMaxPrice = -Infinity;
    for (const bar of this.data) {
      if (bar.low < fullMinPrice) fullMinPrice = bar.low;
      if (bar.high > fullMaxPrice) fullMaxPrice = bar.high;
    }

    // Update canvas dimensions.
    this.resizeCanvas();

    // For the scaling engine, we'll use the full price range.
    if (!this.scalingEngine) {
      this.scalingEngine = new ScalingEngine({
        startTime: this.data[0].time,
        endTime: this.data[this.data.length - 1].time,
        minPrice: fullMinPrice,
        maxPrice: fullMaxPrice,
        width: this.width,
        height: this.height,
        rightMargin: this.rightMargin,
      });
    } else {
      // Update existing engine.
      this.scalingEngine.updatePriceRange(fullMinPrice, fullMaxPrice);
      this.scalingEngine.updateDimensions(this.width, this.height);
    }
  }

  /**
   * Renders the chart: clears the canvas, draws candlesticks and axes.
   * In this updated version, x-positions are computed sequentially with a fixed gap.
   */
  render() {
    // Clear canvas.
    this.ctx.clearRect(0, 0, this.width, this.height);
    // Fill background.
    this.ctx.fillStyle = "#000";
    this.ctx.fillRect(0, 0, this.width, this.height);

    // Get the candle body width (in CSS pixels) from the candlestick options.
    const defaultCandleWidth = this.candleRenderer.options.width;
    // Get the gap in physical pixels, convert it to CSS pixels.
    const gapPhysical = this.candleRenderer.options.gap || 0;
    const gapCss = gapPhysical / this.dpr;

    // Compute x-position sequentially (ignoring time scaling for x).
    for (let i = 0; i < this.data.length; i++) {
      const bar = this.data[i];
      // Compute xCenter so that each candle is placed next to the previous one.
      // For example, start at half the candle width and then add (width + gap) per candle.
      const xCenter = i * (defaultCandleWidth + gapCss) + defaultCandleWidth / 2;
      // Render the candle. (We still use the scaling engine to compute y positions.)
      this.candleRenderer.render(
        this.ctx,
        xCenter,
        bar,
        (price) =>
          (this.scalingEngine ? this.scalingEngine.priceToY(price) : 0) +
          this.panPriceOffset,
        defaultCandleWidth
      );
    }

    // Optionally, draw axes if needed.
    // (Note: since the x-axis now is simply based on indices, time labels may not align.)
    if (this.scalingEngine) {
      this.drawAxes();
    }
  }

  /**
   * Draws tick marks and labels for the time (bottom) and price (right) axes.
   */
  drawAxes() {
    if (!this.scalingEngine) return;

    // For the time axis, we'll still use the scaling engine for now.
    const tickCountTime = 10;
    const totalDuration = this.scalingEngine.endTime - this.scalingEngine.startTime;
    const tickInterval = totalDuration / tickCountTime;
    this.ctx.fillStyle = "#888";
    this.ctx.font = "10px sans-serif";
    this.ctx.textAlign = "center";
    for (let i = 0; i <= tickCountTime; i++) {
      const tickTime = this.scalingEngine.startTime + i * tickInterval;
      const x = this.scalingEngine.timeToX(tickTime) + this.panTimeOffset;
      const label = new Date(tickTime * 1000).toLocaleTimeString();
      this.ctx.fillText(label, x, this.height - 5);
    }

    // Price axis.
    const tickCountPrice = 5;
    const priceRange = this.scalingEngine.maxPrice - this.scalingEngine.minPrice;
    const priceInterval = priceRange / tickCountPrice;
    this.ctx.textAlign = "left";
    for (let i = 0; i <= tickCountPrice; i++) {
      const price = this.scalingEngine.minPrice + i * priceInterval;
      const y = this.scalingEngine.priceToY(price) + this.panPriceOffset;
      const label = price.toFixed(2);
      this.ctx.fillText(label, this.width - this.rightMargin + 5, y);
    }
  }

  /**
   * Handles canvas resize events.
   */
  handleResize() {
    this.resizeCanvas();
    if (this.scalingEngine) {
      this.scalingEngine.updateDimensions(this.width, this.height);
    }
    this.render();
  }

  // --- Panning (drag-to-pan) Event Handlers ---
  onMouseDown(e) {
    this.isDragging = true;
    this.dragStartX = e.clientX;
    this.dragStartY = e.clientY;
    this.initialPanTimeOffset = this.panTimeOffset;
    this.initialPanPriceOffset = this.panPriceOffset;
  }

  onMouseMove(e) {
    if (!this.isDragging) return;
    const deltaX = e.clientX - this.dragStartX;
    const deltaY = e.clientY - this.dragStartY;
    this.panTimeOffset = this.initialPanTimeOffset + deltaX;
    this.panPriceOffset = this.initialPanPriceOffset + deltaY;
    this.render();
  }

  onMouseUp(e) {
    this.isDragging = false;
  }
}
