/**
 * ChartRendererV2 - Professional chart rendering following TradingView architecture
 * 
 * Key improvements:
 * - Uses TimeScaleV2 with proper logical/visual coordinate separation
 * - Efficient viewport culling (only renders visible elements)
 * - Clean separation of data, transformation, and rendering layers
 * - Proper double buffering for flicker-free updates
 */

import { DataSeries } from './DataSeries.js';
import { TimeScaleV2 } from './TimeScaleV2.js';
import { YAxis } from './YAxis.js';
import { ScalingEngine } from './ScalingEngine.js';
import { DeviationBands } from './DeviationBands.js';
import { TapeSpeedIndicator } from './indicators/TapeSpeedIndicator.js';
import { PerpImbalanceIndicator } from './indicators/PerpImbalanceIndicator.js';
import { PremiumIndicator } from './indicators/PremiumIndicator.js';
import { TPOChart } from './TPOChart.js';
import { VolumeProfile } from './VolumeProfile.js';
import { MonteCarloPaths } from './MonteCarloPaths.js';
import { ProbabilityCone } from './ProbabilityCone.js';
import { StochasticDashboard } from './StochasticDashboard.js';

// Panel height configuration
const PANEL_CONFIG = {
  price: { ratio: 0.70 },
  tapeSpeed: { ratio: 0.10 },
  perpImbalance: { ratio: 0.10 },
  premium: { ratio: 0.10 }
};

export class ChartRendererV2 {
  constructor(canvas, config = {}) {
    // Canvas setup
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d', { alpha: false }); // Opaque for better performance
    if (!this.ctx) {
      throw new Error('[ChartRendererV2] Failed to get 2D context from main canvas');
    }
    this.dpr = window.devicePixelRatio || 1;
    
    // Double buffering with OffscreenCanvas (no fallback - modern browsers only)
    this.offscreenCanvas = document.createElement('canvas');
    this.offscreenCanvas.width = canvas.width;
    this.offscreenCanvas.height = canvas.height;
    this.offscreenCtx = this.offscreenCanvas.getContext('2d');
    if (!this.offscreenCtx) {
      throw new Error('[ChartRendererV2] Failed to get 2D context from offscreen canvas');
    }
    
    // Dimensions
    this.width = config.width || canvas.width / this.dpr;
    this.height = config.height || canvas.height / this.dpr;
    this.rightMargin = config.rightMargin || 80;
    
    // Data management
    this.dataSeries = new DataSeries();
    
    // Panel heights (must be calculated first)
    this.updatePanelHeights();
    
    // Time scale (horizontal axis)
    this.timeScale = new TimeScaleV2({
      width: this.width,
      rightMargin: this.rightMargin
    });
    
    // Price scale (vertical axis for main chart)
    // Initialize with default values, will be updated when data is loaded
    this.priceScale = new ScalingEngine({
      startTimeMs: Date.now() - 3600000, // 1 hour ago
      endTimeMs: Date.now(),
      minPrice: 0,
      maxPrice: 100000,
      width: this.width,
      height: this.panels.price.height,
      rightMargin: this.rightMargin,
      priceMargin: 0.1
    });
    this.yAxis = new YAxis();
    
    // Deviation bands renderer
    this.bandsRenderer = new DeviationBands({
      lineColor: config.bandsLineColor || '#333',
      lineWidth: config.bandsLineWidth || 1
    });
    this.bandsEnabled = config.bandsEnabled || false;
    
    // Indicators
    this.indicators = {
      tapeSpeed: new TapeSpeedIndicator({ rightMargin: this.rightMargin }),
      perpImbalance: new PerpImbalanceIndicator({ rightMargin: this.rightMargin }),
      premium: new PremiumIndicator({ rightMargin: this.rightMargin })
    };
    
    // Market Profile components (initially disabled)
    this.tpoChart = new TPOChart({
      width: 200,
      height: this.panels.price.height,
      rightMargin: 10
    });
    this.tpoEnabled = config.tpoEnabled || false;
    
    this.volumeProfile = new VolumeProfile({
      width: 150,
      height: this.panels.price.height,
      mode: 'split'
    });
    this.volumeProfileEnabled = config.volumeProfileEnabled || false;
    
    // Stochastic visualization components
    this.monteCarloPaths = new MonteCarloPaths({
      opacity: 0.15,
      pathDecimationFactor: 2,
      maxVisiblePaths: 100
    });
    this.monteCarloEnabled = config.monteCarloEnabled || false;
    
    this.probabilityCone = new ProbabilityCone({
      gradientSteps: 10,
      animationDuration: 800
    });
    this.probabilityConeEnabled = config.probabilityConeEnabled || false;
    
    // this.greeksPanel = new GreeksPanel({ width: 250, height: 400 }); // Removed - options not needed
    // this.greeksPanelEnabled = config.greeksPanelEnabled || false; // Removed - options not needed
    
    this.stochasticDashboard = new StochasticDashboard({
      width: 300,
      height: 200
    });
    this.stochasticDashboardEnabled = config.stochasticDashboardEnabled || false;
    
    // Rendering state
    this.renderPending = false;
    this.lastRenderTime = 0;
    
    // Initialize canvas
    this.setupCanvas();
    
    // Initialize overlay components that need their own canvases
    this.initializeOverlayComponents();
  }
  
  /**
   * Initialize overlay components with their own canvases
   */
  initializeOverlayComponents() {
    // Greeks panel removed - not needed for crypto
    
    // Create canvas for Stochastic dashboard if enabled
    if (this.stochasticDashboardEnabled) {
      this.createStochasticDashboardCanvas();
    }
  }
  
  /**
   * Create and attach Greeks panel canvas
   */
  /* Removed - Greeks not needed for crypto
  createGreeksPanelCanvas() {
    if (!this.greeksPanel || this.greeksPanel.canvas) return;
    
    const canvas = document.createElement('canvas');
    canvas.className = 'greeks-panel-canvas';
    canvas.style.position = 'absolute';
    canvas.style.top = '60px';
    canvas.style.right = '10px';
    canvas.style.width = `${this.greeksPanel.width}px`;
    canvas.style.height = `${this.greeksPanel.height}px`;
    canvas.style.zIndex = '4';
    canvas.style.pointerEvents = 'auto';
    
    // Append to chart container (parent of main canvas)
    if (this.canvas && this.canvas.parentElement) {
      this.canvas.parentElement.appendChild(canvas);
      this.greeksPanel.init(canvas);
    }
  } */
  
  /**
   * Create and attach Stochastic dashboard canvas
   */
  createStochasticDashboardCanvas() {
    if (!this.stochasticDashboard || this.stochasticDashboard.canvas) return;
    
    const canvas = document.createElement('canvas');
    canvas.className = 'stochastic-dashboard-canvas';
    canvas.style.position = 'absolute';
    canvas.style.bottom = '10px';
    canvas.style.left = '10px';
    canvas.style.width = `${this.stochasticDashboard.width}px`;
    canvas.style.height = `${this.stochasticDashboard.height}px`;
    canvas.style.zIndex = '4';
    canvas.style.pointerEvents = 'auto';
    
    // Append to chart container (parent of main canvas)
    if (this.canvas && this.canvas.parentElement) {
      this.canvas.parentElement.appendChild(canvas);
      this.stochasticDashboard.init(canvas);
    }
  }
  
  /**
   * Setup canvas with proper DPR handling
   */
  setupCanvas() {
    // Set actual canvas size (device pixels)
    this.canvas.width = this.width * this.dpr;
    this.canvas.height = this.height * this.dpr;
    this.offscreenCanvas.width = this.width * this.dpr;
    this.offscreenCanvas.height = this.height * this.dpr;
    
    // Set display size (CSS pixels)
    this.canvas.style.width = `${this.width}px`;
    this.canvas.style.height = `${this.height}px`;
    
    // Re-get contexts after resize (canvas resize clears the context)
    this.ctx = this.canvas.getContext('2d', { alpha: false });
    this.offscreenCtx = this.offscreenCanvas.getContext('2d');
    
    if (!this.ctx || !this.offscreenCtx) {
      console.error('[ChartRendererV2] Lost context after canvas resize');
      return;
    }
    
    // Scale for DPR
    this.ctx.scale(this.dpr, this.dpr);
    this.offscreenCtx.scale(this.dpr, this.dpr);
  }
  
  /**
   * Update panel heights based on window size
   */
  updatePanelHeights() {
    this.panels = {
      price: {
        y: 0,
        height: Math.floor(this.height * PANEL_CONFIG.price.ratio)
      },
      tapeSpeed: {
        y: Math.floor(this.height * PANEL_CONFIG.price.ratio),
        height: Math.floor(this.height * PANEL_CONFIG.tapeSpeed.ratio)
      },
      perpImbalance: {
        y: Math.floor(this.height * (PANEL_CONFIG.price.ratio + PANEL_CONFIG.tapeSpeed.ratio)),
        height: Math.floor(this.height * PANEL_CONFIG.perpImbalance.ratio)
      },
      premium: {
        y: Math.floor(this.height * (PANEL_CONFIG.price.ratio + PANEL_CONFIG.tapeSpeed.ratio + PANEL_CONFIG.perpImbalance.ratio)),
        height: Math.floor(this.height * PANEL_CONFIG.premium.ratio)
      }
    };
  }
  
  /**
   * Add or update data (compatibility with Chart.svelte)
   */
  addData(data) {
    if (Array.isArray(data)) {
      // Historical data load
      console.log('[ChartRendererV2] Loading', data.length, 'bars');
      this.dataSeries.loadBars(data);
      console.log('[ChartRendererV2] After loading, DataSeries has', this.dataSeries.bars.length, 'bars');
    } else {
      // Single bar update
      this.dataSeries.addBar(data);
    }
    this.timeScale.setData(this.dataSeries.bars);
    this.updatePriceScale();
    this.render();
  }
  
  /**
   * Update existing candle (real-time updates)
   */
  updateCandle(bar) {
    this.dataSeries.updateLastBar(bar);
    this.updatePriceScale();
    this.render();
  }
  
  /**
   * Update indicators (compatibility method)
   */
  updateIndicators(time, indicators) {
    // Find the bar with this timestamp and update its indicators
    const bar = this.dataSeries.getBarByTime(time);
    if (bar) {
      for (const [name, value] of Object.entries(indicators)) {
        bar[name] = value;
      }
      this.render();
    }
  }
  
  /**
   * Update single indicator (compatibility method)
   */
  updateIndicator(time, name, value) {
    // Find the bar with this timestamp and update the indicator
    const bar = this.dataSeries.getBarByTime(time);
    if (bar) {
      bar[name] = value;
      this.render();
    }
  }
  
  /**
   * Force immediate render
   */
  forceRender() {
    this.renderImmediate();
  }
  
  /**
   * Set bands enabled (compatibility method)
   */
  setBandsEnabled(enabled) {
    this.bandsEnabled = enabled;
    this.render();
  }
  
  /**
   * Set Monte Carlo paths enabled state
   */
  setMonteCarloEnabled(enabled) {
    this.monteCarloEnabled = enabled;
    if (enabled && this.monteCarloPaths) {
      this.monteCarloPaths.resetAnimation();
    }
    this.render();
  }
  
  /**
   * Set probability cone enabled state
   */
  setProbabilityConeEnabled(enabled) {
    this.probabilityConeEnabled = enabled;
    if (enabled && this.probabilityCone) {
      this.probabilityCone.resetAnimation();
    }
    this.render();
  }
  
  /* Removed - Greeks not needed for crypto
  setGreeksPanelEnabled(enabled) {
    this.greeksPanelEnabled = enabled;
    if (enabled) {
      this.createGreeksPanelCanvas();
    } else if (this.greeksPanel && this.greeksPanel.canvas) {
      // Remove canvas from DOM
      this.greeksPanel.canvas.remove();
      this.greeksPanel.canvas = null;
    }
  } */
  
  /**
   * Set stochastic dashboard enabled state
   */
  setStochasticDashboardEnabled(enabled) {
    this.stochasticDashboardEnabled = enabled;
    if (enabled) {
      this.createStochasticDashboardCanvas();
    } else if (this.stochasticDashboard && this.stochasticDashboard.canvas) {
      // Remove canvas from DOM
      this.stochasticDashboard.canvas.remove();
      this.stochasticDashboard.canvas = null;
    }
  }
  
  /**
   * Toggle TPO chart visibility
   */
  setTPOEnabled(enabled) {
    this.tpoEnabled = enabled;
    if (enabled) {
      if (!this.tpoChart.isInitialized) {
        // Create a canvas for TPO if needed
        const tpoCanvas = document.createElement('canvas');
        tpoCanvas.className = 'tpo-canvas';
        tpoCanvas.style.position = 'absolute';
        tpoCanvas.style.top = '0';
        tpoCanvas.style.right = '0';
        tpoCanvas.style.width = '200px';
        tpoCanvas.style.height = `${this.panels.price.height}px`;
        tpoCanvas.style.pointerEvents = 'none';
        tpoCanvas.style.zIndex = '3';
        this.canvas.parentElement.appendChild(tpoCanvas);
        this.tpoChart.init(tpoCanvas, this.priceScale);
      }
      // Show the canvas
      if (this.tpoChart.canvas) {
        this.tpoChart.canvas.style.display = 'block';
      }
    } else {
      // Hide the canvas
      if (this.tpoChart.canvas) {
        this.tpoChart.canvas.style.display = 'none';
      }
    }
    this.render();
  }
  
  /**
   * Toggle Volume Profile visibility
   */
  setVolumeProfileEnabled(enabled) {
    this.volumeProfileEnabled = enabled;
    if (enabled) {
      if (!this.volumeProfile.isInitialized) {
        // Create a canvas for Volume Profile if needed
        const vpCanvas = document.createElement('canvas');
        vpCanvas.className = 'volume-profile-canvas';
        vpCanvas.style.position = 'absolute';
        vpCanvas.style.top = '0';
        vpCanvas.style.left = '0';
        vpCanvas.style.width = '150px';
        vpCanvas.style.height = `${this.panels.price.height}px`;
        vpCanvas.style.pointerEvents = 'none';
        vpCanvas.style.zIndex = '3';
        this.canvas.parentElement.appendChild(vpCanvas);
        this.volumeProfile.init(vpCanvas, this.priceScale);
      }
      // Show the canvas
      if (this.volumeProfile.canvas) {
        this.volumeProfile.canvas.style.display = 'block';
      }
    } else {
      // Hide the canvas
      if (this.volumeProfile.canvas) {
        this.volumeProfile.canvas.style.display = 'none';
      }
    }
    this.render();
  }
  
  /**
   * Update TPO data
   */
  updateTPO(data) {
    if (this.tpoChart && this.tpoEnabled) {
      this.tpoChart.updateTPO(data);
      // Update price scale reference in case it changed
      this.tpoChart.priceScale = this.priceScale;
    }
  }
  
  /**
   * Update full TPO profile
   */
  updateTPOFullProfile(data) {
    if (this.tpoChart && this.tpoEnabled) {
      this.tpoChart.updateFullProfile(data);
      // Update price scale reference in case it changed
      this.tpoChart.priceScale = this.priceScale;
    }
  }
  
  /**
   * Update Volume Profile data
   */
  updateVolumeProfile(data) {
    if (this.volumeProfile && this.volumeProfileEnabled) {
      this.volumeProfile.updateProfile(data);
      // Update price scale reference in case it changed
      this.volumeProfile.priceScale = this.priceScale;
    }
  }
  
  /**
   * Update full Volume Profile
   */
  updateVolumeProfileFull(data) {
    if (this.volumeProfile && this.volumeProfileEnabled) {
      this.volumeProfile.updateFullProfile(data);
      // Update price scale reference in case it changed
      this.volumeProfile.priceScale = this.priceScale;
    }
  }
  
  /**
   * Toggle Monte Carlo paths visibility
   */
  setMonteCarloEnabled(enabled) {
    this.monteCarloEnabled = enabled;
    if (enabled) {
      // Initialize Monte Carlo paths with scales
      this.monteCarloPaths.init(this.priceScale, this.timeScale);
    }
    this.render();
  }
  
  /**
   * Toggle Probability Cone visibility
   */
  setProbabilityConeEnabled(enabled) {
    this.probabilityConeEnabled = enabled;
    if (enabled) {
      // Initialize probability cone with scales
      this.probabilityCone.init(this.priceScale, this.timeScale);
    }
    this.render();
  }
  
  /* Removed duplicate - Greeks not needed for crypto
  setGreeksPanelEnabled(enabled) {
    // Implementation removed
  } */
  
  /**
   * Toggle Stochastic Dashboard visibility
   */
  setStochasticDashboardEnabled(enabled) {
    this.stochasticDashboardEnabled = enabled;
    if (enabled && !this.stochasticDashboard.isInitialized) {
      // Create a canvas for stochastic dashboard
      const dashboardCanvas = document.createElement('canvas');
      dashboardCanvas.className = 'stochastic-dashboard-canvas';
      dashboardCanvas.style.position = 'absolute';
      dashboardCanvas.style.bottom = '10px';
      dashboardCanvas.style.left = '10px';
      dashboardCanvas.style.width = '300px';
      dashboardCanvas.style.height = '200px';
      dashboardCanvas.style.pointerEvents = 'auto';
      dashboardCanvas.style.zIndex = '4';
      dashboardCanvas.style.backdropFilter = 'blur(10px)';
      this.canvas.parentElement.appendChild(dashboardCanvas);
      this.stochasticDashboard.init(dashboardCanvas);
      
      // Set up model change callback
      this.stochasticDashboard.setModelChangeCallback((model) => {
        // Send model change to backend
        if (this.onModelChange) {
          this.onModelChange(model);
        }
      });
    }
    
    if (this.stochasticDashboard.canvas) {
      this.stochasticDashboard.canvas.style.display = enabled ? 'block' : 'none';
    }
  }
  
  /**
   * Update Monte Carlo paths data
   */
  updateMonteCarloPaths(data) {
    if (this.monteCarloPaths) {
      // Pass price scale and time scale for coordinate transformation
      this.monteCarloPaths.setPriceScale(this.priceScale);
      this.monteCarloPaths.setTimeScale(this.timeScale);
      this.monteCarloPaths.updatePaths(data);
      if (this.monteCarloEnabled) {
        this.render();
      }
    }
  }
  
  /**
   * Update probability cone data
   */
  updateProbabilityCone(data) {
    if (this.probabilityCone) {
      // Pass price scale and time scale for coordinate transformation
      this.probabilityCone.setPriceScale(this.priceScale);
      this.probabilityCone.setTimeScale(this.timeScale);
      this.probabilityCone.updateProbabilities(data);
      if (this.probabilityConeEnabled) {
        this.render();
      }
    }
  }
  
  /* Removed - Greeks not needed for crypto
  updateGreeks(data) {
    if (this.greeksPanel) {
      this.greeksPanel.updateGreeks(data);
      // Greeks panel renders itself when data is updated
    }
  } */
  
  /**
   * Update stochastic parameters
   */
  updateStochasticParameters(data) {
    if (this.stochasticDashboard) {
      this.stochasticDashboard.updateParameters(data);
      // Stochastic dashboard renders itself when data is updated
    }
  }
  
  /**
   * Clear all chart data
   */
  clearData() {
    console.log('[ChartRendererV2] Clearing all data');
    this.dataSeries.clear();
    this.timeScale.reset();
    this.render();
  }
  
  /**
   * Set visible bars for the current timeframe
   */
  setVisibleBars(barCount) {
    console.log('[ChartRendererV2] Setting visible bars to:', barCount);
    if (barCount > 0) {
      this.timeScale.setVisibleBarCount(barCount);
      this.updatePriceScale();
      this.render();
    }
  }
  
  /**
   * Dispose/cleanup
   */
  dispose() {
    this.destroy();
  }
  
  /**
   * Update price scale based on visible data
   */
  updatePriceScale() {
    const visible = this.timeScale.getVisibleData();
    if (visible.data.length === 0) return;
    
    // Find price range
    let minPrice = Infinity;
    let maxPrice = -Infinity;
    
    for (const bar of visible.data) {
      if (bar.low < minPrice) minPrice = bar.low;
      if (bar.high > maxPrice) maxPrice = bar.high;
    }
    
    // Update ScalingEngine with new price range
    this.priceScale.updatePriceRange(minPrice, maxPrice);
  }
  
  /**
   * Main render method with request animation frame batching
   */
  render() {
    if (this.renderPending) return;
    
    this.renderPending = true;
    requestAnimationFrame(() => {
      this.renderPending = false;
      this.renderImmediate();
    });
  }
  
  /**
   * Immediate render (bypasses RAF batching)
   */
  renderImmediate() {
    // Safety checks
    if (!this.offscreenCtx || !this.ctx) {
      console.warn('[ChartRendererV2] Cannot render - context is null');
      return;
    }
    
    const ctx = this.offscreenCtx;
    
    // Clear canvas
    ctx.fillStyle = '#000';
    ctx.fillRect(0, 0, this.width, this.height);
    
    // Render each panel
    this.renderPricePanel(ctx);
    this.renderIndicatorPanel(ctx, 'tapeSpeed');
    this.renderIndicatorPanel(ctx, 'perpImbalance');
    this.renderIndicatorPanel(ctx, 'premium');
    
    // Copy to main canvas (atomic operation prevents flicker)
    this.ctx.clearRect(0, 0, this.width, this.height);
    this.ctx.drawImage(this.offscreenCanvas, 0, 0, this.width, this.height);
  }
  
  /**
   * Render main price panel with candles
   */
  renderPricePanel(ctx) {
    const panel = this.panels.price;
    const visible = this.timeScale.getVisibleData();
    
    // Panel background
    ctx.fillStyle = '#0a0a0a';
    ctx.fillRect(0, panel.y, this.width, panel.height);
    
    // Clip to panel
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, panel.y, this.width - this.rightMargin, panel.height);
    ctx.clip();
    
    if (visible.data.length > 0) {
      // Render stochastic overlays first (behind candles)
      if (this.probabilityConeEnabled) {
        this.probabilityCone.render(ctx, 0, panel.y, this.width - this.rightMargin, panel.height);
      }
      
      if (this.monteCarloEnabled) {
        this.monteCarloPaths.render(ctx, 0, panel.y, this.width - this.rightMargin, panel.height);
      }
      
      // Render candles
      this.renderCandles(ctx, visible, panel);
      
      // Render deviation bands if enabled
      if (this.bandsEnabled) {
        this.renderDeviationBands(ctx, visible, panel);
      }
      
      // Render volume bars (if needed)
      // this.renderVolume(ctx, visible, panel);
    }
    
    ctx.restore();
    
    // Render Y-axis (price scale)
    this.renderPriceAxis(ctx, panel);
    
    // Panel separator
    this.renderPanelSeparator(ctx, panel.y + panel.height);
  }
  
  /**
   * Render deviation bands
   */
  renderDeviationBands(ctx, visible, panel) {
    // Prepare bands data with the expected structure
    const bandsData = [];
    
    for (let i = 0; i < visible.data.length; i++) {
      const bar = visible.data[i];
      // Check if this bar has band data
      if (bar.vwap !== null && bar.vwap !== undefined && bar.vwap > 0) {
        bandsData.push({
          time: bar.time,
          vwap: bar.vwap,
          inner_upper: bar.innerUpperBand,
          inner_lower: bar.innerLowerBand,
          outer_upper: bar.upperBand,
          outer_lower: bar.lowerBand
        });
      }
    }
    
    if (bandsData.length === 0) return;
    
    // Create mapper functions for DeviationBands
    const xMapper = (time) => {
      // Find the index for this timestamp
      for (let i = 0; i < visible.data.length; i++) {
        if (visible.data[i].time === time) {
          const dataIndex = visible.fromIndex + i;
          return this.timeScale.indexToX(dataIndex);
        }
      }
      return null;
    };
    
    const yMapper = (value) => {
      return panel.y + this.priceScale.priceToY(value);
    };
    
    // Render the bands
    this.bandsRenderer.render(ctx, bandsData, xMapper, yMapper);
  }
  
  /**
   * Render candlesticks
   */
  renderCandles(ctx, visible, panel) {
    const barWidth = this.timeScale.getBarWidth();
    const barSpacing = this.timeScale.barSpacing || 0.5;
    const effectiveBarWidth = Math.max(1, barWidth - barSpacing);
    const wickWidth = Math.max(1, effectiveBarWidth * 0.1);
    
    // Debug log first few renders
    if (this.renderCount === undefined) this.renderCount = 0;
    if (this.renderCount < 3) {
      console.log(`[Render ${this.renderCount}] Rendering ${visible.data.length} candles, barWidth: ${barWidth.toFixed(2)}, effectiveBarWidth: ${effectiveBarWidth.toFixed(2)}, fromIndex: ${visible.fromIndex}, toIndex: ${visible.toIndex}`);
      this.renderCount++;
    }
    
    // Iterate through visible data
    for (let i = 0; i < visible.data.length; i++) {
      const bar = visible.data[i];
      const dataIndex = visible.fromIndex + i;
      
      // Get X position for this bar - this should be the center of where the candle goes
      const x = this.timeScale.indexToX(dataIndex);
      if (x < -effectiveBarWidth || x > this.width) continue; // Skip off-screen bars
      
      // Get Y positions
      const yOpen = panel.y + this.priceScale.priceToY(bar.open);
      const yHigh = panel.y + this.priceScale.priceToY(bar.high);
      const yLow = panel.y + this.priceScale.priceToY(bar.low);
      const yClose = panel.y + this.priceScale.priceToY(bar.close);
      
      // Determine color and style based on whether it's a placeholder
      const isPlaceholder = bar.isPlaceholder || (bar.volume === 0 && bar.open === bar.close && bar.high === bar.low);
      const isBullish = bar.close >= bar.open;
      const bodyColor = isPlaceholder ? '#1a1a1a' : (isBullish ? '#26a69a' : '#ef5350');
      const wickColor = isPlaceholder ? '#1a1a1a' : (isBullish ? '#26a69a' : '#ef5350');
      
      // For placeholder candles, just draw a thin line at the close price
      if (isPlaceholder) {
        ctx.strokeStyle = '#333333';
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(x - effectiveBarWidth/2, yClose);
        ctx.lineTo(x + effectiveBarWidth/2, yClose);
        ctx.stroke();
      } else {
        // Draw normal candle
        // Draw wick
        ctx.strokeStyle = wickColor;
        ctx.lineWidth = wickWidth;
        ctx.beginPath();
        ctx.moveTo(x, yHigh);
        ctx.lineTo(x, yLow);
        ctx.stroke();
        
        // Draw body
        const bodyTop = Math.min(yOpen, yClose);
        const bodyHeight = Math.max(1, Math.abs(yClose - yOpen));
        
        ctx.fillStyle = bodyColor;
        ctx.fillRect(x - effectiveBarWidth/2, bodyTop, effectiveBarWidth, bodyHeight);
        
        // Draw body border for better visibility
        if (effectiveBarWidth > 2) {
          ctx.strokeStyle = bodyColor;
          ctx.lineWidth = 1;
          ctx.strokeRect(x - effectiveBarWidth/2, bodyTop, effectiveBarWidth, bodyHeight);
        }
      }
    }
  }
  
  /**
   * Render price axis (Y-axis)
   */
  renderPriceAxis(ctx, panel) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(this.width - this.rightMargin, panel.y, this.rightMargin, panel.height);
    
    // Get current price for highlight
    const lastBar = this.dataSeries.getLastBar();
    const currentPrice = lastBar?.close;
    
    // Set Y-axis range and render
    this.yAxis.updateRange(this.priceScale.minPrice, this.priceScale.maxPrice);
    if (currentPrice) {
      this.yAxis.setCurrentValue(currentPrice);
    }
    
    this.yAxis.render(
      ctx,
      this.width - this.rightMargin,
      panel.y,
      this.rightMargin,
      panel.height,
      {
        showGrid: true,
        gridWidth: this.width - this.rightMargin,
        showCurrentValue: true,
        formatOptions: { isPrice: true }
      }
    );
  }
  
  /**
   * Render indicator panel
   */
  renderIndicatorPanel(ctx, indicatorName) {
    const panel = this.panels[indicatorName];
    const indicator = this.indicators[indicatorName];
    
    if (!indicator || !panel) return;
    
    // Set data and time scale
    indicator.setDataSeries(this.dataSeries);
    indicator.setTimeScale(this.timeScale);
    
    // Render indicator
    indicator.render(ctx, 0, panel.y, this.width, panel.height);
    
    // Panel separator
    this.renderPanelSeparator(ctx, panel.y + panel.height);
  }
  
  /**
   * Render panel separator line
   */
  renderPanelSeparator(ctx, y) {
    ctx.strokeStyle = '#1a1a1a';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(this.width, y);
    ctx.stroke();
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
    
    // Update time scale
    this.timeScale.resize(width, this.rightMargin);
    
    // Update price scale
    this.updatePriceScale();
    
    // Update TPO and Volume Profile if enabled
    if (this.tpoChart) {
      this.tpoChart.resize(200, this.panels.price.height);
      if (this.tpoChart.canvas) {
        this.tpoChart.canvas.style.height = `${this.panels.price.height}px`;
      }
    }
    if (this.volumeProfile) {
      this.volumeProfile.resize(150, this.panels.price.height);
      if (this.volumeProfile.canvas) {
        this.volumeProfile.canvas.style.height = `${this.panels.price.height}px`;
      }
    }
    
    // Force render
    this.renderImmediate();
  }
  
  /**
   * Cleanup
   */
  destroy() {
    // Clear references
    this.canvas = null;
    this.ctx = null;
    this.offscreenCanvas = null;
    this.offscreenCtx = null;
    this.dataSeries = null;
    this.timeScale = null;
    this.priceScale = null;
    this.yAxis = null;
    
    // Destroy indicators
    for (const indicator of Object.values(this.indicators)) {
      if (indicator.destroy) indicator.destroy();
    }
    this.indicators = null;
    
    // Destroy TPO and Volume Profile
    if (this.tpoChart) {
      this.tpoChart.dispose();
      this.tpoChart = null;
    }
    if (this.volumeProfile) {
      this.volumeProfile.dispose();
      this.volumeProfile = null;
    }
    
    // Clean up stochastic components
    // Greeks panel cleanup removed - not needed for crypto
    if (this.stochasticDashboard) {
      if (this.stochasticDashboard.canvas) {
        this.stochasticDashboard.canvas.remove();
      }
      this.stochasticDashboard = null;
    }
    if (this.monteCarloPaths) {
      this.monteCarloPaths = null;
    }
    if (this.probabilityCone) {
      this.probabilityCone = null;
    }
  }
}