/**
 * ChartRenderer - TradingView-style unified chart rendering
 * 
 * Architecture principles from TradingView:
 * 1. Single source of truth for data (DataSeries)
 * 2. Efficient viewport-based rendering (only render visible data)
 * 3. Clean separation of concerns (data, scaling, rendering)
 * 4. Direct canvas rendering (no complex offscreen buffers)
 * 5. Pixel-perfect rendering with proper DPR handling
 */

import { DataSeries } from './DataSeries.js';
import { TimeScale } from './TimeScale.js';
import { Candlestick } from './Candlestick.js';
import { YAxis } from './YAxis.js';
import { ScalingEngine } from './ScalingEngine.js';
import { DeviationBands } from './DeviationBands.js';
import { TapeSpeedIndicator } from './indicators/TapeSpeedIndicator.js';
import { PerpImbalanceIndicator } from './indicators/PerpImbalanceIndicator.js';
import { PremiumIndicator } from './indicators/PremiumIndicator.js';

// Panel height ratios (like TradingView)
const PANEL_RATIOS = {
  price: 0.70,      // 70% for main price chart
  indicator: 0.10   // 10% for each indicator panel
};

export class ChartRenderer {
  constructor(canvas, config = {}) {
    // Canvas setup
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    if (!this.ctx) {
      console.error('[ChartRenderer] Failed to get 2D context from canvas');
      return;
    }
    this.dpr = window.devicePixelRatio || 1;
    
    // Dimensions
    this.width = config.width || canvas.width / this.dpr;
    this.height = config.height || canvas.height / this.dpr;
    this.rightMargin = config.rightMargin || 80;
    
    // Data management (single source of truth)
    this.dataSeries = new DataSeries({
      maxLength: config.maxDataPoints || 10080
    });
    
    // Time scale (x-axis mapping)
    this.timeScale = new TimeScale({
      width: this.width,
      rightMargin: this.rightMargin,
      defaultVisibleBars: config.defaultVisibleBars || 200
    });
    
    // Price scale (y-axis mapping)
    this.priceScale = null; // Will be created when we have data
    
    // Panel heights
    this.updatePanelHeights();
    
    // Renderers
    this.candleRenderer = new Candlestick({
      style: config.candleStyle || 'candles',
      upColor: config.candleUpColor || '#26a69a',
      downColor: config.candleDownColor || '#ef5350',
      wickUpColor: config.wickUpColor || '#26a69a',
      wickDownColor: config.wickDownColor || '#ef5350'
    });
    
    this.yAxis = new YAxis({
      rightMargin: this.rightMargin
    });
    
    this.bandsRenderer = new DeviationBands({
      lineColor: config.bandsLineColor || '#333',
      lineWidth: config.bandsLineWidth || 1
    });
    
    // Indicators
    this.indicators = {
      tapeSpeed: new TapeSpeedIndicator({
        color: config.tapeSpeedColor || '#ffffff',
        lineWidth: config.tapeSpeedWidth || 1,
        rightMargin: this.rightMargin
      }),
      perpImbalance: new PerpImbalanceIndicator({
        rightMargin: this.rightMargin
      }),
      premium: new PremiumIndicator({
        upColor: config.premiumUpColor || '#651319',
        downColor: config.premiumDownColor || '#196513',
        rightMargin: this.rightMargin
      })
    };
    
    // State
    this.bandsEnabled = config.bandsEnabled !== false;
    
    // Initialize
    this.setupCanvas();
  }
  
  /**
   * Setup canvas with proper DPR
   */
  setupCanvas() {
    if (!this.canvas || !this.ctx) {
      console.error('[ChartRenderer] Canvas or context not initialized');
      return;
    }
    
    this.canvas.width = this.width * this.dpr;
    this.canvas.height = this.height * this.dpr;
    this.canvas.style.width = `${this.width}px`;
    this.canvas.style.height = `${this.height}px`;
    this.ctx.scale(this.dpr, this.dpr);
  }
  
  /**
   * Update panel heights based on container
   */
  updatePanelHeights() {
    this.pricePanelHeight = Math.floor(this.height * PANEL_RATIOS.price);
    this.indicatorPanelHeight = Math.floor(this.height * PANEL_RATIOS.indicator);
  }
  
  /**
   * Add data to the chart
   */
  addData(bars) {
    if (Array.isArray(bars)) {
      bars.forEach(bar => this.dataSeries.addBar(bar));
    } else {
      this.dataSeries.addBar(bars);
    }
    
    // Update scales
    this.updateScales();
    
    // Render
    this.render();
  }
  
  /**
   * Update scales with current data
   */
  updateScales() {
    // Update time scale
    this.timeScale.setData(this.dataSeries.data);
    
    // Make sure TimeScale has proper dimensions
    this.timeScale.updateDimensions(this.width, this.rightMargin);
    
    // Update price scale if we have data
    if (this.dataSeries.length > 0) {
      const visibleBars = this.getVisibleBars();
      if (visibleBars.length > 0) {
        // Find price range
        let minPrice = Infinity;
        let maxPrice = -Infinity;
        
        visibleBars.forEach(bar => {
          if (bar && typeof bar.low === 'number' && typeof bar.high === 'number') {
            if (bar.low < minPrice) minPrice = bar.low;
            if (bar.high > maxPrice) maxPrice = bar.high;
          }
        });
        
        // Only update if we found valid prices
        if (minPrice !== Infinity && maxPrice !== -Infinity) {
          // Get time range from visible bars
          const startTimeMs = visibleBars[0].time;
          const endTimeMs = visibleBars[visibleBars.length - 1].time;
          
          // Create or update price scale
          if (!this.priceScale) {
            this.priceScale = new ScalingEngine({
              startTimeMs: startTimeMs,
              endTimeMs: endTimeMs,
              minPrice: minPrice,
              maxPrice: maxPrice,
              width: this.width - this.rightMargin,
              height: this.pricePanelHeight,
              rightMargin: 0, // We already account for margin in width
              priceMargin: 0.05 // 5% padding
            });
          } else {
            // Update existing scale
            this.priceScale.updateDimensions(this.width - this.rightMargin, this.pricePanelHeight);
            this.priceScale.updatePriceRange(minPrice, maxPrice);
          }
        }
      }
    }
  }
  
  /**
   * Get visible bars based on current viewport
   */
  getVisibleBars() {
    if (this.dataSeries.length === 0) return [];
    
    // Get visible data directly from TimeScale
    const visibleData = this.timeScale.getVisibleData();
    
    // Check if we have valid visible data
    if (visibleData && visibleData.data && visibleData.data.length > 0) {
      return visibleData.data;
    }
    
    // Fallback: If TimeScale doesn't have visible data, return recent data from DataSeries
    const allData = this.dataSeries.data;
    if (!allData || allData.length === 0) {
      return [];
    }
    
    // Show last 200 bars or all data if less than 200
    const startIndex = Math.max(0, allData.length - 200);
    return allData.slice(startIndex);
  }
  
  /**
   * Main render method - like TradingView's single render pipeline
   */
  render() {
    // Safety check
    if (!this.ctx || !this.canvas) {
      console.log('[ChartRenderer] No context or canvas');
      return;
    }
    
    // Clear canvas
    this.ctx.clearRect(0, 0, this.width, this.height);
    
    // Background
    this.ctx.fillStyle = '#000';
    this.ctx.fillRect(0, 0, this.width, this.height);
    
    // Always render all panels even if no data (shows empty structure)
    // This ensures backgrounds and axes are visible immediately
    
    let currentY = 0;
    
    // 1. Render price panel
    this.renderPricePanel(0, currentY);
    currentY += this.pricePanelHeight;
    
    // 2. Render tape speed indicator (always render panel)
    this.renderIndicatorPanel('tapeSpeed', 0, currentY);
    currentY += this.indicatorPanelHeight;
    
    // 3. Render perp imbalance indicator (always render panel)
    this.renderIndicatorPanel('perpImbalance', 0, currentY);
    currentY += this.indicatorPanelHeight;
    
    // 4. Render premium indicator (always render panel)
    this.renderIndicatorPanel('premium', 0, currentY);
  }
  
  /**
   * Render the main price panel with candles and bands
   */
  renderPricePanel(x, y) {
    const width = this.width;
    const height = this.pricePanelHeight;
    
    // Clip to panel
    this.ctx.save();
    this.ctx.beginPath();
    this.ctx.rect(x, y, width, height);
    this.ctx.clip();
    
    // Get visible data
    const visibleBars = this.getVisibleBars();
    if (visibleBars.length === 0) {
      // Still draw empty panel with axes
      this.ctx.fillStyle = '#000';
      this.ctx.fillRect(x, y, width, height);
      
      // Draw empty Y-axis
      const axisX = width - this.rightMargin;
      this.ctx.fillStyle = '#0E1013';
      this.ctx.fillRect(axisX, y, this.rightMargin, height);
      
      this.ctx.restore();
      this.drawSeparator(x, y + height, width);
      return;
    }
    
    // Create mappers
    const xMapper = (time) => this.timeScale.timeToX(time);
    const yMapper = (price) => {
      if (!this.priceScale) return y + height / 2;
      return y + this.priceScale.priceToY(price);
    };
    
    // Render deviation bands if enabled
    if (this.bandsEnabled) {
      const bandsData = visibleBars.filter(bar => bar.vwap).map(bar => ({
        time: bar.time,
        vwap: bar.vwap,
        outer_upper: bar.upperBand,
        outer_lower: bar.lowerBand,
        inner_upper: bar.innerUpperBand,
        inner_lower: bar.innerLowerBand
      }));
      
      if (bandsData.length > 0) {
        this.bandsRenderer.render(this.ctx, bandsData, xMapper, yMapper);
      }
    }
    
    // Render candles
    const barWidth = this.timeScale.getBarWidth();
    visibleBars.forEach(bar => {
      const barX = xMapper(bar.time);
      // Candlestick expects: ctx, x, candle, yMapper, barWidth
      this.candleRenderer.render(
        this.ctx,
        barX,
        bar,
        yMapper,
        barWidth
      );
    });
    
    // Render y-axis
    if (this.priceScale) {
      const minPrice = this.priceScale.minValue;
      const maxPrice = this.priceScale.maxValue;
      this.yAxis.updateRange(minPrice, maxPrice);
      
      // Set current price for the highlighted box
      const lastBar = this.dataSeries.getLastBar();
      if (lastBar && lastBar.close) {
        this.yAxis.setCurrentValue(lastBar.close);
      }
      
      // YAxis render expects: ctx, x, y, width, height, options
      // We want the axis on the right side
      const axisX = width - this.rightMargin;
      this.yAxis.render(this.ctx, axisX, y, this.rightMargin, height, {
        showGrid: true,
        gridWidth: width - this.rightMargin,
        showCurrentValue: true,
        formatOptions: { isPrice: true }
      });
    }
    
    this.ctx.restore();
    
    // Draw separator
    this.drawSeparator(x, y + height, width);
  }
  
  /**
   * Render an indicator panel
   */
  renderIndicatorPanel(indicatorName, x, y) {
    const width = this.width;
    const height = this.indicatorPanelHeight;
    const indicator = this.indicators[indicatorName];
    
    if (!indicator) return;
    
    // Set data and time scale
    indicator.setDataSeries(this.dataSeries);
    indicator.setTimeScale(this.timeScale);
    
    // Render
    indicator.render(this.ctx, x, y, width, height);
    
    // Draw separator
    this.drawSeparator(x, y + height, width);
  }
  
  /**
   * Draw panel separator line
   */
  drawSeparator(x, y, width) {
    this.ctx.strokeStyle = '#1a1a1a';
    this.ctx.lineWidth = 1;
    this.ctx.beginPath();
    this.ctx.moveTo(x, y);
    this.ctx.lineTo(x + width, y);
    this.ctx.stroke();
  }
  
  /**
   * Handle resize
   */
  resize(width, height) {
    this.width = width;
    this.height = height;
    
    // Update canvas
    this.setupCanvas();
    
    // Update panel heights
    this.updatePanelHeights();
    
    // Update scales
    this.timeScale.updateDimensions(width, this.rightMargin);
    this.updateScales();
    
    // Re-render
    this.render();
  }
  
  /**
   * Update candle data
   */
  updateCandle(candle) {
    const time = candle.time;
    const existing = this.dataSeries.getBarByTime(time);
    
    if (existing) {
      // Update existing bar
      this.dataSeries.updateIndicator(time, 'high', Math.max(existing.high, candle.high));
      this.dataSeries.updateIndicator(time, 'low', Math.min(existing.low, candle.low));
      this.dataSeries.updateIndicator(time, 'close', candle.close);
      this.dataSeries.updateIndicator(time, 'volume', candle.volume);
    } else {
      // Add new bar
      this.dataSeries.addBar(candle);
    }
    
    this.updateScales();
    this.render();
  }
  
  /**
   * Update indicator value
   */
  updateIndicator(time, indicatorName, value) {
    this.dataSeries.updateIndicator(time, indicatorName, value);
    this.render();
  }
  
  /**
   * Set bands enabled
   */
  setBandsEnabled(enabled) {
    this.bandsEnabled = enabled;
    this.render();
  }
  
  /**
   * Clean up
   */
  dispose() {
    this.dataSeries.clear();
    this.canvas = null;
    this.ctx = null;
  }
}