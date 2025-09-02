/**
 * StochasticDashboard.js - Real-time stochastic model parameters visualization
 * 
 * Displays drift, volatility, jump intensity, and mean reversion parameters
 * with sparkline history and model selection controls.
 */

export class StochasticDashboard {
  constructor(config = {}) {
    // Dashboard configuration
    this.width = config.width || 300;
    this.height = config.height || 200;
    this.backgroundColor = config.backgroundColor || 'rgba(10, 10, 10, 0.95)';
    this.borderColor = config.borderColor || '#1a1a1a';
    
    // Visual configuration
    this.driftUpColor = { r: 34, g: 197, b: 94 };     // Green
    this.driftDownColor = { r: 239, g: 68, b: 68 };   // Red
    this.volatilityColor = { r: 251, g: 191, b: 36 }; // Yellow
    this.jumpColor = { r: 147, g: 51, b: 234 };       // Purple
    this.meanReversionColor = { r: 100, g: 149, b: 237 }; // Blue
    
    // Model types
    this.models = {
      gbm: 'Geometric Brownian Motion',
      jump: 'Jump Diffusion',
      meanReversion: 'Ornstein-Uhlenbeck'
    };
    
    // Current state
    this.selectedModel = 'gbm';
    this.parameters = {
      drift: 0,
      volatility: 0,
      jumpIntensity: 0,
      jumpSize: 0,
      meanReversionRate: 0,
      meanReversionLevel: 0
    };
    
    // Historical data for sparklines
    this.history = {
      drift: [],
      volatility: [],
      jumpIntensity: [],
      meanReversionRate: []
    };
    this.maxHistoryPoints = 50;
    
    // Drift contributors
    this.driftContributors = {
      riskFreeRate: 0,
      dividendYield: 0,
      costOfCarry: 0,
      convexityAdjustment: 0
    };
    
    // Canvas references
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
    
    // Animation state
    this.animationFrame = null;
    this.sparklineAnimation = 0;
  }
  
  /**
   * Initialize dashboard with canvas
   */
  init(canvas) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    
    // Set canvas size
    const dpr = window.devicePixelRatio || 1;
    canvas.width = this.width * dpr;
    canvas.height = this.height * dpr;
    canvas.style.width = `${this.width}px`;
    canvas.style.height = `${this.height}px`;
    
    this.ctx.scale(dpr, dpr);
    
    // Add event listeners
    this.setupEventListeners();
    
    this.isInitialized = true;
    
    // Initial render
    this.render();
  }
  
  /**
   * Setup event listeners
   */
  setupEventListeners() {
    if (!this.canvas) return;
    
    this.canvas.addEventListener('click', (e) => this.onClick(e));
    this.canvas.addEventListener('mousemove', (e) => this.onMouseMove(e));
  }
  
  /**
   * Update stochastic parameters
   */
  updateParameters(data) {
    if (!data) return;
    
    // Update parameters
    this.parameters = {
      drift: data.drift || 0,
      volatility: data.volatility || 0,
      jumpIntensity: data.jump_intensity || 0,
      jumpSize: data.jump_size || 0,
      meanReversionRate: data.mean_reversion_rate || 0,
      meanReversionLevel: data.mean_reversion_level || 0
    };
    
    // Update drift contributors if provided
    if (data.drift_contributors) {
      this.driftContributors = data.drift_contributors;
    }
    
    // Update history
    this.updateHistory();
    
    // Set model if provided
    if (data.model) {
      this.selectedModel = data.model;
    }
    
    // Trigger render
    this.render();
  }
  
  /**
   * Update historical data
   */
  updateHistory() {
    const time = Date.now();
    
    // Add to history
    this.history.drift.push({ time, value: this.parameters.drift });
    this.history.volatility.push({ time, value: this.parameters.volatility });
    this.history.jumpIntensity.push({ time, value: this.parameters.jumpIntensity });
    this.history.meanReversionRate.push({ time, value: this.parameters.meanReversionRate });
    
    // Trim history
    for (const key in this.history) {
      if (this.history[key].length > this.maxHistoryPoints) {
        this.history[key].shift();
      }
    }
  }
  
  /**
   * Main render method
   */
  render() {
    if (!this.ctx || !this.isInitialized) return;
    
    const ctx = this.ctx;
    
    // Clear canvas with glass morphism effect
    ctx.fillStyle = this.backgroundColor;
    ctx.fillRect(0, 0, this.width, this.height);
    
    // Apply subtle gradient overlay
    const gradient = ctx.createLinearGradient(0, 0, 0, this.height);
    gradient.addColorStop(0, 'rgba(255, 255, 255, 0.02)');
    gradient.addColorStop(1, 'rgba(255, 255, 255, 0)');
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, this.width, this.height);
    
    // Draw border
    ctx.strokeStyle = this.borderColor;
    ctx.lineWidth = 1;
    ctx.strokeRect(0, 0, this.width, this.height);
    
    // Draw model selector
    this.drawModelSelector(ctx);
    
    // Draw parameters based on selected model
    let yOffset = 60;
    
    // Always show drift and volatility
    this.drawDrift(ctx, yOffset);
    yOffset += 45;
    
    this.drawVolatility(ctx, yOffset);
    yOffset += 45;
    
    // Model-specific parameters
    if (this.selectedModel === 'jump') {
      this.drawJumpIntensity(ctx, yOffset);
    } else if (this.selectedModel === 'meanReversion') {
      this.drawMeanReversion(ctx, yOffset);
    }
    
    // Animate sparklines
    this.animateSparklines();
  }
  
  /**
   * Draw model selector buttons
   */
  drawModelSelector(ctx) {
    const buttonWidth = 90;
    const buttonHeight = 25;
    const buttonY = 10;
    const spacing = 5;
    
    let x = 10;
    
    for (const [key, name] of Object.entries(this.models)) {
      const isSelected = key === this.selectedModel;
      
      // Button background
      if (isSelected) {
        ctx.fillStyle = 'rgba(100, 149, 237, 0.2)';
        ctx.fillRect(x, buttonY, buttonWidth, buttonHeight);
      }
      
      // Button border
      ctx.strokeStyle = isSelected ? '#6495ed' : '#333333';
      ctx.lineWidth = 1;
      ctx.strokeRect(x, buttonY, buttonWidth, buttonHeight);
      
      // Button text
      ctx.fillStyle = isSelected ? '#ffffff' : '#888888';
      ctx.font = '11px monospace';
      const shortName = key.toUpperCase();
      const textWidth = ctx.measureText(shortName).width;
      ctx.fillText(shortName, x + (buttonWidth - textWidth) / 2, buttonY + 16);
      
      x += buttonWidth + spacing;
    }
  }
  
  /**
   * Draw drift parameter with contributors
   */
  drawDrift(ctx, y) {
    const value = this.parameters.drift;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('DRIFT (μ)', 10, y);
    
    // Value with color based on direction
    const color = value >= 0 ? this.driftUpColor : this.driftDownColor;
    ctx.fillStyle = `rgb(${color.r}, ${color.g}, ${color.b})`;
    ctx.font = 'bold 14px monospace';
    ctx.fillText(`${(value * 100).toFixed(3)}%`, 10, y + 18);
    
    // Sparkline
    this.drawSparkline(ctx, this.history.drift, 120, y, 100, 25, color);
    
    // Contributors breakdown (mini bar chart)
    if (this.driftContributors) {
      const barX = 230;
      const barY = y;
      const barWidth = 60;
      const barHeight = 25;
      
      // Background
      ctx.fillStyle = 'rgba(255, 255, 255, 0.02)';
      ctx.fillRect(barX, barY, barWidth, barHeight);
      
      // Stacked contributors
      let stackY = barY + barHeight;
      const contributors = [
        { key: 'riskFreeRate', color: { r: 100, g: 149, b: 237 } },
        { key: 'dividendYield', color: { r: 147, g: 51, b: 234 } },
        { key: 'costOfCarry', color: { r: 251, g: 191, b: 36 } }
      ];
      
      for (const contrib of contributors) {
        const value = this.driftContributors[contrib.key] || 0;
        const height = Math.abs(value) * 1000; // Scale for visibility
        
        ctx.fillStyle = `rgba(${contrib.color.r}, ${contrib.color.g}, ${contrib.color.b}, 0.5)`;
        ctx.fillRect(barX, stackY - height, barWidth, height);
        stackY -= height;
      }
    }
    
    // Trend indicator
    if (this.history.drift.length > 1) {
      const recent = this.history.drift.slice(-5);
      const trend = recent[recent.length - 1].value - recent[0].value;
      const trendSymbol = trend > 0 ? '↑' : trend < 0 ? '↓' : '→';
      
      ctx.fillStyle = trend > 0 ? '#22c55e' : trend < 0 ? '#ef4444' : '#888888';
      ctx.font = '12px monospace';
      ctx.fillText(trendSymbol, 100, y + 18);
    }
  }
  
  /**
   * Draw volatility parameter
   */
  drawVolatility(ctx, y) {
    const value = this.parameters.volatility;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('VOLATILITY (σ)', 10, y);
    
    // Value with warning color for high volatility
    const isHighVol = value > 0.5;
    const color = isHighVol ? this.volatilityColor : { r: 200, g: 200, b: 200 };
    ctx.fillStyle = `rgb(${color.r}, ${color.g}, ${color.b})`;
    ctx.font = 'bold 14px monospace';
    ctx.fillText(`${(value * 100).toFixed(2)}%`, 10, y + 18);
    
    // Warning indicator for extreme volatility
    if (value > 0.8) {
      ctx.fillStyle = 'rgba(251, 191, 36, 0.8)';
      ctx.font = '10px monospace';
      ctx.fillText('⚠ HIGH', 80, y + 18);
    }
    
    // Sparkline
    this.drawSparkline(ctx, this.history.volatility, 120, y, 100, 25, color);
    
    // Volatility regime indicator
    const regimeX = 230;
    const regimeY = y;
    const regimeSize = 25;
    
    // Draw volatility meter
    this.drawVolatilityMeter(ctx, regimeX, regimeY, regimeSize, value);
  }
  
  /**
   * Draw jump intensity parameter
   */
  drawJumpIntensity(ctx, y) {
    const intensity = this.parameters.jumpIntensity;
    const size = this.parameters.jumpSize;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('JUMP (λ)', 10, y);
    
    // Intensity value
    ctx.fillStyle = `rgb(${this.jumpColor.r}, ${this.jumpColor.g}, ${this.jumpColor.b})`;
    ctx.font = 'bold 14px monospace';
    ctx.fillText(`${intensity.toFixed(3)}`, 10, y + 18);
    
    // Jump size
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    ctx.fillText(`Size: ${(size * 100).toFixed(1)}%`, 10, y + 32);
    
    // Sparkline
    this.drawSparkline(ctx, this.history.jumpIntensity, 120, y, 100, 25, this.jumpColor);
    
    // Jump visualization
    this.drawJumpVisualization(ctx, 230, y, 60, 35, intensity);
  }
  
  /**
   * Draw mean reversion parameters
   */
  drawMeanReversion(ctx, y) {
    const rate = this.parameters.meanReversionRate;
    const level = this.parameters.meanReversionLevel;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('MEAN REV (θ)', 10, y);
    
    // Rate value
    ctx.fillStyle = `rgb(${this.meanReversionColor.r}, ${this.meanReversionColor.g}, ${this.meanReversionColor.b})`;
    ctx.font = 'bold 14px monospace';
    ctx.fillText(`${rate.toFixed(3)}`, 10, y + 18);
    
    // Reversion level
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    ctx.fillText(`Level: $${level.toFixed(2)}`, 10, y + 32);
    
    // Sparkline
    this.drawSparkline(ctx, this.history.meanReversionRate, 120, y, 100, 25, this.meanReversionColor);
    
    // Half-life calculation
    if (rate > 0) {
      const halfLife = Math.log(2) / rate;
      ctx.fillStyle = '#555555';
      ctx.font = '9px monospace';
      ctx.fillText(`T½: ${halfLife.toFixed(1)}d`, 230, y + 18);
    }
  }
  
  /**
   * Draw sparkline chart
   */
  drawSparkline(ctx, data, x, y, width, height, color) {
    if (data.length < 2) return;
    
    // Find min/max for scaling
    let min = Infinity;
    let max = -Infinity;
    
    for (const point of data) {
      min = Math.min(min, point.value);
      max = Math.max(max, point.value);
    }
    
    if (min === max) {
      min -= 0.01;
      max += 0.01;
    }
    
    // Draw sparkline
    ctx.strokeStyle = `rgba(${color.r}, ${color.g}, ${color.b}, 0.5)`;
    ctx.lineWidth = 1;
    ctx.beginPath();
    
    for (let i = 0; i < data.length; i++) {
      const px = x + (i / (data.length - 1)) * width;
      const py = y + height - ((data[i].value - min) / (max - min)) * height;
      
      if (i === 0) {
        ctx.moveTo(px, py);
      } else {
        ctx.lineTo(px, py);
      }
    }
    
    ctx.stroke();
    
    // Draw area under curve
    ctx.fillStyle = `rgba(${color.r}, ${color.g}, ${color.b}, 0.1)`;
    ctx.lineTo(x + width, y + height);
    ctx.lineTo(x, y + height);
    ctx.closePath();
    ctx.fill();
    
    // Animate last point
    if (this.sparklineAnimation < 1) {
      const lastPoint = data[data.length - 1];
      const px = x + width;
      const py = y + height - ((lastPoint.value - min) / (max - min)) * height;
      
      ctx.fillStyle = `rgba(${color.r}, ${color.g}, ${color.b}, ${1 - this.sparklineAnimation})`;
      ctx.beginPath();
      ctx.arc(px, py, 3 + this.sparklineAnimation * 2, 0, Math.PI * 2);
      ctx.fill();
    }
  }
  
  /**
   * Draw volatility meter
   */
  drawVolatilityMeter(ctx, x, y, size, value) {
    const centerX = x + size / 2;
    const centerY = y + size / 2;
    const radius = size / 2 - 2;
    
    // Background circle
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.1)';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(centerX, centerY, radius, 0, Math.PI * 2);
    ctx.stroke();
    
    // Volatility arc
    const angle = value * Math.PI * 2;
    const gradient = ctx.createConicGradient(0, centerX, centerY);
    gradient.addColorStop(0, 'rgba(34, 197, 94, 0.5)');
    gradient.addColorStop(0.3, 'rgba(251, 191, 36, 0.5)');
    gradient.addColorStop(0.6, 'rgba(239, 68, 68, 0.5)');
    gradient.addColorStop(1, 'rgba(147, 51, 234, 0.5)');
    
    ctx.strokeStyle = gradient;
    ctx.lineWidth = 3;
    ctx.beginPath();
    ctx.arc(centerX, centerY, radius, -Math.PI / 2, -Math.PI / 2 + angle);
    ctx.stroke();
  }
  
  /**
   * Draw jump visualization
   */
  drawJumpVisualization(ctx, x, y, width, height, intensity) {
    // Draw random jump events based on intensity
    const numJumps = Math.floor(intensity * 10);
    
    for (let i = 0; i < numJumps; i++) {
      const jumpX = x + Math.random() * width;
      const jumpY = y + Math.random() * height;
      const jumpSize = 2 + Math.random() * 3;
      
      ctx.fillStyle = `rgba(${this.jumpColor.r}, ${this.jumpColor.g}, ${this.jumpColor.b}, ${0.3 + Math.random() * 0.5})`;
      ctx.beginPath();
      ctx.arc(jumpX, jumpY, jumpSize, 0, Math.PI * 2);
      ctx.fill();
    }
  }
  
  /**
   * Animate sparklines
   */
  animateSparklines() {
    this.sparklineAnimation += 0.05;
    
    if (this.sparklineAnimation < 1) {
      this.animationFrame = requestAnimationFrame(() => this.render());
    } else {
      this.sparklineAnimation = 0;
    }
  }
  
  /**
   * Handle click events
   */
  onClick(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    
    // Check model selector buttons
    if (y >= 10 && y <= 35) {
      const buttonWidth = 90;
      const spacing = 5;
      let buttonX = 10;
      
      for (const key of Object.keys(this.models)) {
        if (x >= buttonX && x <= buttonX + buttonWidth) {
          this.selectedModel = key;
          
          // Emit model change event
          if (this.onModelChange) {
            this.onModelChange(key);
          }
          
          this.render();
          break;
        }
        buttonX += buttonWidth + spacing;
      }
    }
  }
  
  /**
   * Handle mouse move events
   */
  onMouseMove(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    
    // Check if hovering over model buttons
    if (y >= 10 && y <= 35) {
      this.canvas.style.cursor = 'pointer';
    } else {
      this.canvas.style.cursor = 'default';
    }
  }
  
  /**
   * Set model change callback
   */
  setModelChangeCallback(callback) {
    this.onModelChange = callback;
  }
  
  /**
   * Clear dashboard
   */
  clear() {
    this.parameters = {
      drift: 0,
      volatility: 0,
      jumpIntensity: 0,
      jumpSize: 0,
      meanReversionRate: 0,
      meanReversionLevel: 0
    };
    
    this.history = {
      drift: [],
      volatility: [],
      jumpIntensity: [],
      meanReversionRate: []
    };
    
    if (this.animationFrame) {
      cancelAnimationFrame(this.animationFrame);
      this.animationFrame = null;
    }
    
    if (this.ctx) {
      this.ctx.fillStyle = this.backgroundColor;
      this.ctx.fillRect(0, 0, this.width, this.height);
    }
  }
  
  /**
   * Dispose resources
   */
  dispose() {
    this.clear();
    
    if (this.canvas) {
      this.canvas.removeEventListener('click', this.onClick);
      this.canvas.removeEventListener('mousemove', this.onMouseMove);
    }
    
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
  }
}