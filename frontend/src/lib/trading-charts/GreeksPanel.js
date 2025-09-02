/**
 * GreeksPanel.js - Professional options Greeks visualization panel
 * 
 * Displays real-time Greeks with visual indicators, heat maps, and interactive controls.
 * Follows TradingView's professional design patterns.
 */

export class GreeksPanel {
  constructor(config = {}) {
    // Panel configuration
    this.width = config.width || 250;
    this.height = config.height || 400;
    this.backgroundColor = config.backgroundColor || 'rgba(10, 10, 10, 0.95)';
    this.borderColor = config.borderColor || '#1a1a1a';
    
    // Visual configuration
    this.positiveColor = { r: 34, g: 197, b: 94 };   // Green
    this.negativeColor = { r: 239, g: 68, b: 68 };   // Red
    this.neutralColor = { r: 156, g: 163, b: 175 };  // Gray
    this.accentColor = { r: 100, g: 149, b: 237 };   // Blue
    
    // Greeks data
    this.greeksData = null;
    this.historicalGreeks = [];
    this.maxHistoryPoints = 100;
    
    // Strike selection
    this.selectedStrike = null;
    this.strikeRange = { min: 0, max: 0 };
    
    // Animation
    this.animationProgress = {};
    this.targetValues = {};
    this.currentValues = {};
    
    // Canvas references
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
    
    // Interaction state
    this.isDragging = false;
    this.dragStartY = 0;
    this.dragStartStrike = 0;
  }
  
  /**
   * Initialize the panel with a canvas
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
   * Setup event listeners for interaction
   */
  setupEventListeners() {
    if (!this.canvas) return;
    
    this.canvas.addEventListener('mousedown', (e) => this.onMouseDown(e));
    this.canvas.addEventListener('mousemove', (e) => this.onMouseMove(e));
    this.canvas.addEventListener('mouseup', (e) => this.onMouseUp(e));
    this.canvas.addEventListener('wheel', (e) => this.onWheel(e));
  }
  
  /**
   * Update Greeks data
   */
  updateGreeks(data) {
    if (!data) return;
    
    this.greeksData = data;
    
    // Update strike range
    if (data.strike) {
      this.selectedStrike = data.strike;
      this.strikeRange.min = data.spot * 0.8;
      this.strikeRange.max = data.spot * 1.2;
    }
    
    // Store historical data
    this.historicalGreeks.push({
      time: Date.now(),
      delta: data.delta,
      gamma: data.gamma,
      theta: data.theta,
      vega: data.vega,
      rho: data.rho
    });
    
    // Trim history
    if (this.historicalGreeks.length > this.maxHistoryPoints) {
      this.historicalGreeks.shift();
    }
    
    // Update target values for animation
    this.targetValues = {
      delta: data.delta || 0,
      gamma: data.gamma || 0,
      theta: data.theta || 0,
      vega: data.vega || 0,
      rho: data.rho || 0,
      iv: data.implied_volatility || 0
    };
    
    // Initialize current values if needed
    if (!this.currentValues.delta) {
      this.currentValues = { ...this.targetValues };
    }
    
    // Trigger render
    this.render();
  }
  
  /**
   * Main render method
   */
  render() {
    if (!this.ctx || !this.isInitialized) return;
    
    const ctx = this.ctx;
    
    // Clear canvas
    ctx.fillStyle = this.backgroundColor;
    ctx.fillRect(0, 0, this.width, this.height);
    
    // Draw border
    ctx.strokeStyle = this.borderColor;
    ctx.lineWidth = 1;
    ctx.strokeRect(0, 0, this.width, this.height);
    
    // Draw title
    this.drawTitle(ctx);
    
    // Draw strike selector
    this.drawStrikeSelector(ctx, 40);
    
    // Draw Greeks sections
    let yOffset = 100;
    
    // Delta
    this.drawDelta(ctx, yOffset);
    yOffset += 60;
    
    // Gamma
    this.drawGamma(ctx, yOffset);
    yOffset += 60;
    
    // Theta
    this.drawTheta(ctx, yOffset);
    yOffset += 60;
    
    // Vega
    this.drawVega(ctx, yOffset);
    yOffset += 60;
    
    // Implied Volatility
    this.drawImpliedVolatility(ctx, yOffset);
    
    // Animate values
    this.animateValues();
  }
  
  /**
   * Draw panel title
   */
  drawTitle(ctx) {
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 14px monospace';
    ctx.fillText('OPTIONS GREEKS', 10, 20);
    
    // Subtitle with spot price
    if (this.greeksData && this.greeksData.spot) {
      ctx.fillStyle = '#888888';
      ctx.font = '11px monospace';
      ctx.fillText(`Spot: $${this.greeksData.spot.toFixed(2)}`, 10, 35);
    }
  }
  
  /**
   * Draw strike price selector
   */
  drawStrikeSelector(ctx, y) {
    ctx.fillStyle = '#666666';
    ctx.font = '11px monospace';
    ctx.fillText('Strike:', 10, y + 12);
    
    // Strike value box
    const boxX = 60;
    const boxY = y;
    const boxWidth = 180;
    const boxHeight = 25;
    
    // Background
    ctx.fillStyle = 'rgba(255, 255, 255, 0.05)';
    ctx.fillRect(boxX, boxY, boxWidth, boxHeight);
    
    // Border
    ctx.strokeStyle = this.isDragging ? '#6495ed' : '#333333';
    ctx.lineWidth = 1;
    ctx.strokeRect(boxX, boxY, boxWidth, boxHeight);
    
    // Strike value
    if (this.selectedStrike) {
      ctx.fillStyle = '#ffffff';
      ctx.font = 'bold 12px monospace';
      ctx.fillText(`$${this.selectedStrike.toFixed(2)}`, boxX + 10, boxY + 17);
      
      // Moneyness indicator
      if (this.greeksData && this.greeksData.spot) {
        const moneyness = this.selectedStrike / this.greeksData.spot;
        let moneynessText = '';
        let moneynessColor = '';
        
        if (moneyness < 0.97) {
          moneynessText = 'ITM';
          moneynessColor = '#22c55e';
        } else if (moneyness > 1.03) {
          moneynessText = 'OTM';
          moneynessColor = '#ef4444';
        } else {
          moneynessText = 'ATM';
          moneynessColor = '#6495ed';
        }
        
        ctx.fillStyle = moneynessColor;
        ctx.font = '10px monospace';
        ctx.fillText(moneynessText, boxX + boxWidth - 35, boxY + 17);
      }
    }
  }
  
  /**
   * Draw Delta with directional indicator
   */
  drawDelta(ctx, y) {
    const value = this.currentValues.delta || 0;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('DELTA', 10, y);
    
    // Value
    const color = value >= 0 ? this.positiveColor : this.negativeColor;
    ctx.fillStyle = `rgb(${color.r}, ${color.g}, ${color.b})`;
    ctx.font = 'bold 16px monospace';
    ctx.fillText(value.toFixed(4), 10, y + 20);
    
    // Visual indicator (arrow)
    const arrowX = 100;
    const arrowY = y + 10;
    const arrowSize = Math.abs(value) * 20;
    
    ctx.save();
    ctx.translate(arrowX, arrowY);
    
    if (value > 0) {
      // Up arrow
      ctx.fillStyle = `rgba(${this.positiveColor.r}, ${this.positiveColor.g}, ${this.positiveColor.b}, 0.5)`;
      ctx.beginPath();
      ctx.moveTo(0, -arrowSize);
      ctx.lineTo(-5, 0);
      ctx.lineTo(5, 0);
      ctx.closePath();
      ctx.fill();
    } else if (value < 0) {
      // Down arrow
      ctx.fillStyle = `rgba(${this.negativeColor.r}, ${this.negativeColor.g}, ${this.negativeColor.b}, 0.5)`;
      ctx.beginPath();
      ctx.moveTo(0, arrowSize);
      ctx.lineTo(-5, 0);
      ctx.lineTo(5, 0);
      ctx.closePath();
      ctx.fill();
    }
    
    ctx.restore();
    
    // Hedge indicator
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    const hedgeShares = Math.abs(value * 100);
    ctx.fillText(`Hedge: ${hedgeShares.toFixed(0)} shares`, 10, y + 35);
  }
  
  /**
   * Draw Gamma with risk heat map
   */
  drawGamma(ctx, y) {
    const value = this.currentValues.gamma || 0;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('GAMMA', 10, y);
    
    // Value
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 16px monospace';
    ctx.fillText(value.toFixed(6), 10, y + 20);
    
    // Risk heat map
    const heatMapX = 100;
    const heatMapY = y;
    const heatMapWidth = 140;
    const heatMapHeight = 30;
    
    // Calculate risk level (0-1)
    const riskLevel = Math.min(1, Math.abs(value) * 1000);
    
    // Create gradient
    const gradient = ctx.createLinearGradient(heatMapX, 0, heatMapX + heatMapWidth, 0);
    gradient.addColorStop(0, 'rgba(34, 197, 94, 0.3)');
    gradient.addColorStop(0.5, 'rgba(251, 191, 36, 0.3)');
    gradient.addColorStop(1, 'rgba(239, 68, 68, 0.3)');
    
    ctx.fillStyle = gradient;
    ctx.fillRect(heatMapX, heatMapY, heatMapWidth, heatMapHeight);
    
    // Risk indicator
    const indicatorX = heatMapX + riskLevel * heatMapWidth;
    ctx.strokeStyle = '#ffffff';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(indicatorX, heatMapY);
    ctx.lineTo(indicatorX, heatMapY + heatMapHeight);
    ctx.stroke();
    
    // Risk label
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    const riskText = riskLevel < 0.3 ? 'Low Risk' : riskLevel < 0.7 ? 'Med Risk' : 'High Risk';
    ctx.fillText(riskText, 10, y + 35);
  }
  
  /**
   * Draw Theta with decay visualization
   */
  drawTheta(ctx, y) {
    const value = this.currentValues.theta || 0;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('THETA', 10, y);
    
    // Value (typically negative for long options)
    const color = value >= 0 ? this.positiveColor : this.negativeColor;
    ctx.fillStyle = `rgb(${color.r}, ${color.g}, ${color.b})`;
    ctx.font = 'bold 16px monospace';
    ctx.fillText(value.toFixed(4), 10, y + 20);
    
    // Daily decay visualization
    const decayBarX = 100;
    const decayBarY = y + 5;
    const decayBarWidth = 140;
    const decayBarHeight = 20;
    
    // Background
    ctx.fillStyle = 'rgba(255, 255, 255, 0.05)';
    ctx.fillRect(decayBarX, decayBarY, decayBarWidth, decayBarHeight);
    
    // Decay amount
    const decayPercent = Math.min(1, Math.abs(value) / 0.05);
    const decayWidth = decayPercent * decayBarWidth;
    
    ctx.fillStyle = `rgba(${this.negativeColor.r}, ${this.negativeColor.g}, ${this.negativeColor.b}, 0.5)`;
    ctx.fillRect(decayBarX, decayBarY, decayWidth, decayBarHeight);
    
    // Daily P&L
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    const dailyPL = value * 100; // Per contract
    ctx.fillText(`Daily: $${dailyPL.toFixed(2)}`, 10, y + 35);
  }
  
  /**
   * Draw Vega with sensitivity meter
   */
  drawVega(ctx, y) {
    const value = this.currentValues.vega || 0;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('VEGA', 10, y);
    
    // Value
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 16px monospace';
    ctx.fillText(value.toFixed(4), 10, y + 20);
    
    // Sensitivity meter
    const meterX = 100;
    const meterY = y + 5;
    const meterRadius = 15;
    
    // Draw meter arc
    ctx.strokeStyle = 'rgba(100, 149, 237, 0.3)';
    ctx.lineWidth = 3;
    ctx.beginPath();
    ctx.arc(meterX + meterRadius, meterY + meterRadius, meterRadius, Math.PI, 2 * Math.PI);
    ctx.stroke();
    
    // Draw sensitivity indicator
    const sensitivity = Math.min(1, Math.abs(value) / 0.5);
    const angle = Math.PI + sensitivity * Math.PI;
    
    ctx.strokeStyle = `rgba(${this.accentColor.r}, ${this.accentColor.g}, ${this.accentColor.b}, 0.8)`;
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(meterX + meterRadius, meterY + meterRadius);
    ctx.lineTo(
      meterX + meterRadius + Math.cos(angle) * (meterRadius - 3),
      meterY + meterRadius + Math.sin(angle) * (meterRadius - 3)
    );
    ctx.stroke();
    
    // Volatility impact
    ctx.fillStyle = '#666666';
    ctx.font = '10px monospace';
    const volImpact = value * 100; // 1% vol change impact
    ctx.fillText(`1% Vol: $${volImpact.toFixed(2)}`, 10, y + 35);
  }
  
  /**
   * Draw Implied Volatility
   */
  drawImpliedVolatility(ctx, y) {
    const value = this.currentValues.iv || 0;
    
    // Label
    ctx.fillStyle = '#888888';
    ctx.font = '11px monospace';
    ctx.fillText('IMPLIED VOL', 10, y);
    
    // Value as percentage
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 16px monospace';
    ctx.fillText(`${(value * 100).toFixed(1)}%`, 10, y + 20);
    
    // Historical IV sparkline
    if (this.historicalGreeks.length > 1) {
      const sparklineX = 100;
      const sparklineY = y;
      const sparklineWidth = 140;
      const sparklineHeight = 30;
      
      // Find min/max for scaling
      let minIV = Infinity;
      let maxIV = -Infinity;
      
      for (const point of this.historicalGreeks) {
        if (point.iv) {
          minIV = Math.min(minIV, point.iv);
          maxIV = Math.max(maxIV, point.iv);
        }
      }
      
      if (minIV !== Infinity && maxIV !== -Infinity) {
        ctx.strokeStyle = 'rgba(100, 149, 237, 0.5)';
        ctx.lineWidth = 1;
        ctx.beginPath();
        
        for (let i = 0; i < this.historicalGreeks.length; i++) {
          const point = this.historicalGreeks[i];
          if (!point.iv) continue;
          
          const x = sparklineX + (i / (this.historicalGreeks.length - 1)) * sparklineWidth;
          const y = sparklineY + sparklineHeight - ((point.iv - minIV) / (maxIV - minIV)) * sparklineHeight;
          
          if (i === 0) {
            ctx.moveTo(x, y);
          } else {
            ctx.lineTo(x, y);
          }
        }
        
        ctx.stroke();
      }
    }
  }
  
  /**
   * Animate value transitions
   */
  animateValues() {
    let needsAnimation = false;
    
    for (const key in this.targetValues) {
      if (this.currentValues[key] !== this.targetValues[key]) {
        const diff = this.targetValues[key] - this.currentValues[key];
        this.currentValues[key] += diff * 0.1; // Smooth animation
        
        if (Math.abs(diff) > 0.0001) {
          needsAnimation = true;
        }
      }
    }
    
    if (needsAnimation) {
      requestAnimationFrame(() => this.render());
    }
  }
  
  /**
   * Mouse event handlers
   */
  onMouseDown(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    
    // Check if clicking on strike selector
    if (x >= 60 && x <= 240 && y >= 40 && y <= 65) {
      this.isDragging = true;
      this.dragStartY = y;
      this.dragStartStrike = this.selectedStrike;
    }
  }
  
  onMouseMove(e) {
    if (!this.isDragging) return;
    
    const rect = this.canvas.getBoundingClientRect();
    const y = e.clientY - rect.top;
    
    // Update strike based on drag
    const deltaY = y - this.dragStartY;
    const strikeChange = deltaY * 10; // $10 per pixel
    
    this.selectedStrike = Math.max(
      this.strikeRange.min,
      Math.min(this.strikeRange.max, this.dragStartStrike - strikeChange)
    );
    
    // Trigger re-render
    this.render();
  }
  
  onMouseUp(e) {
    this.isDragging = false;
    
    // Emit strike change event if needed
    if (this.onStrikeChange) {
      this.onStrikeChange(this.selectedStrike);
    }
    
    this.render();
  }
  
  onWheel(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    
    // Check if over strike selector
    if (x >= 60 && x <= 240 && y >= 40 && y <= 65) {
      e.preventDefault();
      
      const delta = e.deltaY > 0 ? -5 : 5;
      this.selectedStrike = Math.max(
        this.strikeRange.min,
        Math.min(this.strikeRange.max, this.selectedStrike + delta)
      );
      
      if (this.onStrikeChange) {
        this.onStrikeChange(this.selectedStrike);
      }
      
      this.render();
    }
  }
  
  /**
   * Set strike change callback
   */
  setStrikeChangeCallback(callback) {
    this.onStrikeChange = callback;
  }
  
  /**
   * Clear data
   */
  clear() {
    this.greeksData = null;
    this.historicalGreeks = [];
    this.currentValues = {};
    this.targetValues = {};
    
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
      this.canvas.removeEventListener('mousedown', this.onMouseDown);
      this.canvas.removeEventListener('mousemove', this.onMouseMove);
      this.canvas.removeEventListener('mouseup', this.onMouseUp);
      this.canvas.removeEventListener('wheel', this.onWheel);
    }
    
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
  }
}