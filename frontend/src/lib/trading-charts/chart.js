// chart.js

import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { VolumeChart } from './volume.js';
import { Crosshair } from './crosshair.js';
import { TapeSpeed } from './tapeSpeed.js';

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
   * @param {Array} config.data - Array of candlestick data objects.
   * @param {Object} config.candleOptions - Options for candlestick styling.
   * @param {number} [config.rightMargin=40] - Space reserved on the right for the price axis.
   */
  constructor(canvas, config = {}) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    // Device pixel ratio for high-DPI rendering.
    this.dpr = window.devicePixelRatio || 1;
    this.rightMargin = config.rightMargin || 40;

    this.resizeCanvas();

    // Price (candlestick) data.
    this.data = (config.data || []).sort((a, b) => a.time - b.time);
    // Volume data will be set later.
    this.volumeData = [];
    this.volumeMax = 0;
    // Tape speed data (array of objects with at least { time, value }).
    this.tapeSpeedData = [];

    // Instantiate the candlestick renderer.
    this.candleRenderer = new Candlestick(config.candleOptions);
    // Create the VolumeChart instance.
    this.volumeChart = new VolumeChart({
      // For a 1 physical pixel bar, set barWidth in CSS pixels.
      barWidth: 1 / this.dpr,
      // Gap in physical pixels.
      gap: config.candleOptions.gap || 0,
      upColor: config.candleOptions.upColor || "#4bffb5",
      downColor: config.candleOptions.downColor || "#ff4976"
    });
    // Create the Crosshair instance.
    this.crosshair = new Crosshair({
      color: "rgba(255,255,255,0.8)",
      lineWidth: 1,
      dashPattern: [4, 4]
    });
    // Instantiate the TapeSpeed renderer (line in white).
    this.tapeSpeed = new TapeSpeed({
      lineColor: "#fff",
      lineWidth: 1,
      dashPattern: []
    });

    // We'll use a scaling engine to map price values to y coordinates for the price panel.
    this.scalingEngine = null;

    // Pan offsets.
    this.panTimeOffset = 0;  // Horizontal offset.
    this.panPriceOffset = 0; // Vertical offset for the price panel.

    // Dragging state.
    this.isDragging = false;
    this.dragStartX = 0;
    this.dragStartY = 0;
    this.initialPanTimeOffset = 0;
    this.initialPanPriceOffset = 0;

    if (this.data.length) {
      this.updateAxes();
      this.render();
    }

    // Set up event listeners.
    this.canvas.addEventListener('mousedown', this.onMouseDown.bind(this));
    this.canvas.addEventListener('mousemove', this.onMouseMove.bind(this));
    this.canvas.addEventListener('mouseup', this.onMouseUp.bind(this));
    this.canvas.addEventListener('mouseleave', this.onMouseLeave.bind(this));
    window.addEventListener('resize', debounce(() => this.handleResize(), 100));
  }

  /**
   * Sets new candlestick data and re-renders.
   * @param {Array} data - New candlestick data objects.
   */
  setData(data) {
    this.data = data.sort((a, b) => a.time - b.time);
    this.updateAxes();
    this.render();
  }

  /**
   * Sets new volume data.
   * @param {Array} volumeData - Array of volume objects.
   */
  setVolumeData(volumeData) {
    this.volumeData = volumeData.sort((a, b) => a.time - b.time);
    this.volumeMax = this.volumeData.reduce((max, v) => Math.max(max, v.value), 0);
    this.render();
  }

  /**
   * Sets new tape speed data.
   * Tape speed data should be an array of objects with at least { time, value }.
   */
  setTapeSpeedData(tapeSpeedData) {
    this.tapeSpeedData = tapeSpeedData.sort((a, b) => a.time - b.time);
    this.render();
  }

  /**
   * Resizes the canvas for high-DPI rendering.
   */
  resizeCanvas() {
    this.width = this.canvas.clientWidth;
    this.height = this.canvas.clientHeight;
    this.canvas.width = this.width * this.dpr;
    this.canvas.height = this.height * this.dpr;
    this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    this.ctx.imageSmoothingEnabled = false;
  }

  /**
   * Updates the scaling engine for mapping price values to y coordinates.
   * The price panel occupies the top 70% of the canvas.
   */
  updateAxes() {
    let fullMinPrice = Infinity;
    let fullMaxPrice = -Infinity;
    for (const bar of this.data) {
      if (bar.low < fullMinPrice) fullMinPrice = bar.low;
      if (bar.high > fullMaxPrice) fullMaxPrice = bar.high;
    }
    this.resizeCanvas();

    const pricePanelHeight = this.height * 0.7;
    if (!this.scalingEngine) {
      this.scalingEngine = new ScalingEngine({
        startTime: this.data[0].time,
        endTime: this.data[this.data.length - 1].time,
        minPrice: fullMinPrice,
        maxPrice: fullMaxPrice,
        width: this.width,
        height: pricePanelHeight,
        rightMargin: this.rightMargin,
      });
    } else {
      this.scalingEngine.updatePriceRange(fullMinPrice, fullMaxPrice);
      this.scalingEngine.updateDimensions(this.width, pricePanelHeight);
    }
  }

  /**
   * Renders the entire chart including the price panel, volume panel (with separator),
   * and overlays the tape speed line on the volume panel.
   */
  render() {
    this.ctx.clearRect(0, 0, this.width, this.height);
    // Fill background.
    this.ctx.fillStyle = "#000";
    this.ctx.fillRect(0, 0, this.width, this.height);

    // Define panel heights.
    const pricePanelHeight = this.height * 0.7;
    const volumePanelHeight = this.height - pricePanelHeight;

    // Render the price chart in the top panel.
    this.ctx.save();
    this.ctx.beginPath();
    this.ctx.rect(0, 0, this.width, pricePanelHeight);
    this.ctx.clip();
    this.renderPriceChart(0, 0, this.width, pricePanelHeight);
    this.ctx.restore();

    // Draw a horizontal separator line between the panels.
    this.ctx.beginPath();
    this.ctx.moveTo(0, pricePanelHeight);
    this.ctx.lineTo(this.width, pricePanelHeight);
    this.ctx.strokeStyle = "#666";
    this.ctx.lineWidth = 1;
    this.ctx.stroke();

    // Render the volume chart in the bottom panel.
    this.renderVolumeChart(0, pricePanelHeight, this.width, volumePanelHeight);

    // Render the tape speed line over the volume panel.
    this.renderTapeSpeedChart(0, pricePanelHeight, this.width, volumePanelHeight);

    // Draw axes for the price panel.
    if (this.scalingEngine) {
      this.drawAxes();
    }

    // Finally, draw the crosshair overlay.
    this.crosshair.render(this.ctx, this.width, this.height);
  }

  /**
   * Renders the candlestick price chart.
   */
  renderPriceChart(x, y, panelWidth, panelHeight) {
    const defaultCandleWidth = this.candleRenderer.options.width;
    const gapPhysical = this.candleRenderer.options.gap || 0;
    const gapCss = gapPhysical / this.dpr;
    for (let i = 0; i < this.data.length; i++) {
      const bar = this.data[i];
      const xCenter = x + i * (defaultCandleWidth + gapCss) + defaultCandleWidth / 2 + this.panTimeOffset;
      const yMapper = (price) => this.scalingEngine.priceToY(price);
      this.candleRenderer.render(
        this.ctx,
        xCenter,
        bar,
        (price) => y + yMapper(price) + this.panPriceOffset,
        defaultCandleWidth
      );
    }
  }

  /**
   * Renders the volume chart.
   */
  renderVolumeChart(x, y, panelWidth, panelHeight) {
    this.volumeChart.render(
      this.ctx,
      this.volumeData,
      x,
      y,
      panelWidth,
      panelHeight,
      this.panTimeOffset,
      this.dpr
    );
  }

  /**
   * Renders the tape speed line over the volume panel.
   * It maps the lowest tape speed to the panel bottom and the highest to the panel top.
   */
  renderTapeSpeedChart(x, y, panelWidth, panelHeight) {
    if (!this.tapeSpeedData || this.tapeSpeedData.length === 0) return;
    // Compute min and max tape speed.
    const minTape = this.tapeSpeedData.reduce((min, d) => Math.min(min, d.value), Infinity);
    const maxTape = this.tapeSpeedData.reduce((max, d) => Math.max(max, d.value), -Infinity);
    const range = maxTape - minTape || 1;
    // Use the same spacing as the volume chart.
    const gapPhysical = this.volumeChart.options.gap;
    const gapCss = gapPhysical / this.dpr;
    const barW = this.volumeChart.options.barWidth;
    // Transform tape speed data to add an x coordinate.
    const tapeData = this.tapeSpeedData.map((pt, i) => {
      return {
        ...pt,
        x: x + i * (barW + gapCss) + barW / 2 + this.panTimeOffset
      };
    });
    // y-mapper: lowest tape speed maps to y + panelHeight; highest maps to y.
    const yMapper = (pt) => y + panelHeight - ((pt.value - minTape) / range) * panelHeight;
    // Render the tape speed line using our TapeSpeed module.
    this.tapeSpeed.render(this.ctx, tapeData, (time) => 0, yMapper);
  }

  /**
   * Draws axes for the price panel.
   */
  drawAxes() {
    if (!this.scalingEngine) return;
    const tickCountPrice = 5;
    const priceRange = this.scalingEngine.maxPrice - this.scalingEngine.minPrice;
    const priceInterval = priceRange / tickCountPrice;
    this.ctx.textAlign = "left";
    this.ctx.fillStyle = "#888";
    for (let i = 0; i <= tickCountPrice; i++) {
      const price = this.scalingEngine.minPrice + i * priceInterval;
      const yPos = this.scalingEngine.priceToY(price) + this.panPriceOffset;
      const label = price.toFixed(2);
      this.ctx.fillText(label, this.width - this.rightMargin + 5, yPos);
    }
  }

  /**
   * Handles canvas resize events.
   */
  handleResize() {
    this.resizeCanvas();
    if (this.scalingEngine) {
      this.scalingEngine.updateDimensions(this.width, this.height * 0.7);
    }
    this.render();
  }

  // --- Panning and Crosshair Event Handlers ---
  onMouseDown(e) {
    this.isDragging = true;
    this.dragStartX = e.clientX;
    this.dragStartY = e.clientY;
    this.initialPanTimeOffset = this.panTimeOffset;
    this.initialPanPriceOffset = this.panPriceOffset;
  }

  onMouseMove(e) {
    const rect = this.canvas.getBoundingClientRect();
    const mouseX = e.clientX - rect.left;
    const mouseY = e.clientY - rect.top;
    if (!this.isDragging) {
      this.crosshair.updatePosition(mouseX, mouseY);
      this.crosshair.setVisible(true);
    }
    if (this.isDragging) {
      const deltaX = e.clientX - this.dragStartX;
      const deltaY = e.clientY - this.dragStartY;
      this.panTimeOffset = this.initialPanTimeOffset + deltaX;
      this.panPriceOffset = this.initialPanPriceOffset + deltaY;
    }
    this.render();
  }

  onMouseUp(e) {
    this.isDragging = false;
    this.render();
  }

  onMouseLeave(e) {
    this.crosshair.setVisible(false);
    this.render();
  }
}
