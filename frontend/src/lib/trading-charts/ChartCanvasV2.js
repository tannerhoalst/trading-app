/**
 * ChartCanvasV2.js
 * 
 * Complete rewrite using TradingView-like architecture
 * Single DataSeries, unified rendering pipeline
 */

import { Chart } from './Chart.js';
import { TimeScale } from './TimeScale.js';
import { DataSeries } from './DataSeries.js';
import { TapeSpeedIndicator } from './indicators/TapeSpeedIndicator.js';
import { PerpImbalanceIndicator } from './indicators/PerpImbalanceIndicator.js';
import { PremiumIndicator } from './indicators/PremiumIndicator.js';

// Panel ratio constants (from PixelMapper.js)
const PRICE_PANEL_RATIO = 0.70; // 70% of available height
const INDICATOR_PANEL_RATIO = 0.10; // 10% for each indicator

export class ChartCanvasV2 {
  constructor(canvas, config = {}) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.dpr = window.devicePixelRatio || 1;
    
    // Dimensions
    this.width = config.initialWidth || canvas.clientWidth;
    this.height = config.initialHeight || canvas.clientHeight;
    this.rightMargin = config.rightMargin || 80;
    
    // Panel ratios
    this.pricePanelRatio = PRICE_PANEL_RATIO;
    this.indicatorPanelRatio = INDICATOR_PANEL_RATIO;
    this._updatePanelHeights();
    
    // Create unified data series (single source of truth)
    this.dataSeries = new DataSeries({
      maxLength: config.maxDataPoints || 10080
    });
    
    // Create shared time scale
    this.timeScale = new TimeScale({
      width: this.width,
      rightMargin: this.rightMargin,
      defaultVisibleBars: config.defaultVisibleBars || 200
    });
    
    // Link TimeScale to DataSeries
    this.timeScale.setData(this.dataSeries.data);
    
    // Create chart (renders candles and bands)
    this.chart = new Chart({
      candleStyle: config.candleStyle || 'candles',
      candleUpColor: config.candleUpColor || '#26a69a',
      candleDownColor: config.candleDownColor || '#ef5350',
      wickUpColor: config.wickUpColor || '#26a69a',
      wickDownColor: config.wickDownColor || '#ef5350',
      rightMargin: this.rightMargin,
      timeScale: this.timeScale,
      maxDataPoints: config.maxDataPoints || 10080
    });
    
    // Set chart data to use DataSeries
    this.chart.data = this.dataSeries.data;
    
    // Create indicators
    this.tapeSpeed = new TapeSpeedIndicator({
      color: config.tapeSpeedColor || '#ffffff',
      lineWidth: config.tapeSpeedWidth || 1,
      rightMargin: this.rightMargin
    });
    
    this.perpImbalance = new PerpImbalanceIndicator({
      rightMargin: this.rightMargin
    });
    
    this.premium = new PremiumIndicator({
      upColor: config.premiumUpColor || '#651319',
      downColor: config.premiumDownColor || '#196513',
      rightMargin: this.rightMargin
    });
    
    // Link indicators to data series and time scale
    this.tapeSpeed.setDataSeries(this.dataSeries);
    this.tapeSpeed.setTimeScale(this.timeScale);
    
    this.perpImbalance.setDataSeries(this.dataSeries);
    this.perpImbalance.setTimeScale(this.timeScale);
    
    this.premium.setDataSeries(this.dataSeries);
    this.premium.setTimeScale(this.timeScale);
    
    // Subscribe to data updates
    this.dataSeries.onUpdate((type, index) => {
      this.handleDataUpdate(type, index);
    });
    
    // Initialize canvas
    this.handleResize(this.width, this.height);
  }
  
  /**
   * Handle data series updates
   */
  handleDataUpdate(type, index) {
    // Update data references - critical for proper rendering
    this.timeScale.setData(this.dataSeries.data);
    this.chart.data = this.dataSeries.data;
    
    // Update chart's internal TimeScale data as well
    if (this.chart.timeScale) {
      this.chart.timeScale.setData(this.dataSeries.data);
    }
    
    // Render on next frame
    requestAnimationFrame(() => this.render());
  }
  
  /**
   * Update panel heights based on container
   */
  _updatePanelHeights() {
    const containerHeight = this.height;
    this.pricePanelHeight = Math.floor(containerHeight * this.pricePanelRatio);
    this.indicatorPanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
    this.imbalancePanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
    this.premiumPanelHeight = containerHeight - this.pricePanelHeight - 
                            this.indicatorPanelHeight - this.imbalancePanelHeight - 3; // 3px for separators
  }
  
  /**
   * Handle canvas resize
   */
  handleResize(width, height) {
    this.width = width;
    this.height = height;
    
    // Update panel heights
    this._updatePanelHeights();
    
    // Resize canvas with DPR
    this.canvas.width = this.width * this.dpr;
    this.canvas.height = this.height * this.dpr;
    
    // Set transform for DPR
    this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    this.ctx.imageSmoothingEnabled = false;
    
    // Update TimeScale dimensions
    this.timeScale.updateDimensions(this.width, this.rightMargin);
    
    // Update chart dimensions
    if (this.chart) {
      this.chart.updateDimensions(this.width, this.pricePanelHeight);
    }
    
    // Render
    this.render();
  }
  
  /**
   * Main render method
   */
  render() {
    // Clear canvas
    this.ctx.clearRect(0, 0, this.width, this.height);
    
    // Fill background
    this.ctx.fillStyle = '#000';
    this.ctx.fillRect(0, 0, this.width, this.height);
    
    let currentY = 0;
    
    // Render price chart
    this.renderPricePanel(0, currentY, this.width, this.pricePanelHeight);
    currentY += this.pricePanelHeight + 1;
    
    // Render tape speed
    this.renderIndicatorPanel(this.tapeSpeed, 0, currentY, this.width, this.indicatorPanelHeight);
    currentY += this.indicatorPanelHeight + 1;
    
    // Render perp imbalance
    this.renderIndicatorPanel(this.perpImbalance, 0, currentY, this.width, this.imbalancePanelHeight);
    currentY += this.imbalancePanelHeight + 1;
    
    // Render premium
    this.renderIndicatorPanel(this.premium, 0, currentY, this.width, this.premiumPanelHeight);
  }
  
  /**
   * Render price panel
   */
  renderPricePanel(x, y, width, height) {
    this.ctx.save();
    
    // Set clipping
    this.ctx.beginPath();
    this.ctx.rect(x, y, width, height);
    this.ctx.clip();
    
    // Render chart
    if (this.chart && this.dataSeries.length > 0) {
      this.chart.render(this.ctx, x, y, width, height);
    }
    
    this.ctx.restore();
    
    // Draw separator
    this.ctx.strokeStyle = '#1a1a1a';
    this.ctx.lineWidth = 1;
    this.ctx.beginPath();
    this.ctx.moveTo(x, y + height);
    this.ctx.lineTo(x + width, y + height);
    this.ctx.stroke();
  }
  
  /**
   * Render indicator panel
   */
  renderIndicatorPanel(indicator, x, y, width, height) {
    this.ctx.save();
    
    // Set clipping
    this.ctx.beginPath();
    this.ctx.rect(x, y, width, height);
    this.ctx.clip();
    
    // Render indicator
    if (indicator && this.dataSeries.length > 0) {
      indicator.render(this.ctx, x, y, width, height);
    }
    
    this.ctx.restore();
    
    // Draw separator
    this.ctx.strokeStyle = '#1a1a1a';
    this.ctx.lineWidth = 1;
    this.ctx.beginPath();
    this.ctx.moveTo(x, y + height);
    this.ctx.lineTo(x + width, y + height);
    this.ctx.stroke();
  }
  
  // ===== Data Management Methods =====
  
  /**
   * Load historical data
   */
  setHistoricalData(data) {
    this.dataSeries.loadHistoricalData(data);
    this.timeScale.updateVisibleRange();
    this.render();
  }
  
  /**
   * Add new candle
   */
  newCandle(candle) {
    const time = candle.time || candle.openTime;
    if (!time) return;
    
    this.dataSeries.addBar(candle);
  }
  
  /**
   * Update existing candle
   */
  updateCandle(candle) {
    const time = candle.time || candle.openTime;
    if (!time) return;
    
    this.dataSeries.addBar(candle); // addBar handles updates too
  }
  
  /**
   * Update tape speed
   */
  updateTapeSpeed(time, value) {
    this.dataSeries.updateIndicator(time, 'tapeSpeed', value);
  }
  
  /**
   * Update open interest
   */
  updateOpenInterest(time, value) {
    this.dataSeries.updateIndicator(time, 'openInterest', value);
  }
  
  /**
   * Update perp imbalance
   */
  updatePerpImbalance(time, value) {
    this.dataSeries.updateIndicator(time, 'perpImbalance', value);
  }
  
  /**
   * Update premium
   */
  updatePremium(time, value) {
    this.dataSeries.updateIndicator(time, 'premium', value);
  }
  
  /**
   * Update bands
   */
  updateBands(time, bands) {
    this.dataSeries.updateIndicators(time, {
      vwap: bands.vwap,
      upperBand: bands.outer_upper,
      lowerBand: bands.outer_lower,
      innerUpperBand: bands.inner_upper,
      innerLowerBand: bands.inner_lower
    });
  }
  
  /**
   * Set bands enabled
   */
  setBandsEnabled(enabled) {
    if (this.chart) {
      this.chart.setBandsEnabled(enabled);
      this.render();
    }
  }
  
  /**
   * Set candle style
   */
  setCandleStyle(style) {
    if (this.chart) {
      this.chart.setCandleStyle(style);
      this.render();
    }
  }
  
  /**
   * Clean up
   */
  dispose() {
    // Clear data
    this.dataSeries.clear();
    
    // Dispose chart
    if (this.chart) {
      this.chart.dispose();
    }
    
    // Clear references
    this.canvas = null;
    this.ctx = null;
    this.dataSeries = null;
    this.timeScale = null;
    this.chart = null;
    this.tapeSpeed = null;
    this.perpImbalance = null;
    this.premium = null;
  }
}