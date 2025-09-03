/**
 * ProbabilityCone.js - Interactive probability distribution visualization
 * 
 * Renders a fan chart showing probability distributions over time with
 * interactive hover tooltips and real-time updates.
 */

export class ProbabilityCone {
  constructor(config = {}) {
    // Visual configuration
    this.coneColor = config.coneColor || { r: 100, g: 149, b: 237 }; // Cornflower blue
    this.gradientSteps = config.gradientSteps || 10;
    this.showGrid = config.showGrid !== false;
    this.animationDuration = config.animationDuration || 800;
    
    // Probability levels to display
    this.probabilityLevels = [0.99, 0.95, 0.90, 0.75, 0.50, 0.25, 0.10, 0.05, 0.01];
    
    // State
    this.probabilityData = null;
    this.hoveredPoint = null;
    this.animationProgress = 0;
    this.animationStartTime = null;
    this.isAnimating = false;
    
    // Tooltip
    this.tooltipCanvas = null;
    this.tooltipCtx = null;
    
    // Chart references
    this.priceScale = null;
    this.timeScale = null;
    
    // Interaction state
    this.mouseX = 0;
    this.mouseY = 0;
    this.isHovering = false;
  }
  
  /**
   * Initialize with chart scales
   */
  init(priceScale, timeScale) {
    this.priceScale = priceScale;
    this.timeScale = timeScale;
    
    // Create tooltip canvas
    this.createTooltipCanvas();
  }
  
  /**
   * Set price scale for coordinate transformation
   */
  setPriceScale(priceScale) {
    this.priceScale = priceScale;
  }
  
  /**
   * Set time scale for coordinate transformation
   */
  setTimeScale(timeScale) {
    this.timeScale = timeScale;
  }
  
  /**
   * Create offscreen canvas for tooltip rendering
   */
  createTooltipCanvas() {
    if (typeof document !== 'undefined') {
      this.tooltipCanvas = document.createElement('canvas');
      this.tooltipCanvas.width = 200;
      this.tooltipCanvas.height = 100;
      this.tooltipCtx = this.tooltipCanvas.getContext('2d');
    }
  }
  
  /**
   * Update probability distribution data
   */
  updateProbabilities(data) {
    if (!data || !data.probabilities) return;
    
    this.probabilityData = this.processProbabilityData(data.probabilities);
    this.startAnimation();
  }
  
  /**
   * Reset animation state
   */
  resetAnimation() {
    this.animationStartTime = null;
    this.isAnimating = false;
    this.animationProgress = 0;
  }
  
  /**
   * Process raw probability data into renderable format
   */
  processProbabilityData(raw) {
    if (!raw.times || !raw.distributions) return null;
    
    const processed = {
      times: raw.times,
      percentiles: {}
    };
    
    // Calculate percentiles for each time point
    for (const level of this.probabilityLevels) {
      processed.percentiles[level] = [];
    }
    
    for (let t = 0; t < raw.times.length; t++) {
      const distribution = raw.distributions[t];
      
      if (distribution && distribution.prices && distribution.probabilities) {
        // Calculate percentiles from distribution
        const percentiles = this.calculatePercentiles(
          distribution.prices,
          distribution.probabilities
        );
        
        for (const level of this.probabilityLevels) {
          processed.percentiles[level].push(percentiles[level]);
        }
      }
    }
    
    return processed;
  }
  
  /**
   * Calculate percentiles from price/probability pairs
   */
  calculatePercentiles(prices, probabilities) {
    // Create cumulative distribution
    const cumulative = [];
    let sum = 0;
    
    for (let i = 0; i < probabilities.length; i++) {
      sum += probabilities[i];
      cumulative.push({
        price: prices[i],
        cumProb: sum
      });
    }
    
    // Normalize if needed
    if (sum !== 1) {
      for (let i = 0; i < cumulative.length; i++) {
        cumulative[i].cumProb /= sum;
      }
    }
    
    // Extract percentiles
    const percentiles = {};
    
    for (const level of this.probabilityLevels) {
      // Find price at this percentile
      let price = prices[0];
      
      for (let i = 0; i < cumulative.length; i++) {
        if (cumulative[i].cumProb >= level) {
          // Linear interpolation
          if (i > 0) {
            const prev = cumulative[i - 1];
            const curr = cumulative[i];
            const t = (level - prev.cumProb) / (curr.cumProb - prev.cumProb);
            price = prev.price + t * (curr.price - prev.price);
          } else {
            price = cumulative[i].price;
          }
          break;
        }
      }
      
      percentiles[level] = price;
    }
    
    return percentiles;
  }
  
  /**
   * Start animation
   */
  startAnimation() {
    this.animationStartTime = performance.now();
    this.isAnimating = true;
    this.animationProgress = 0;
  }
  
  /**
   * Main render method
   */
  render(ctx, x, y, width, height) {
    if (!this.priceScale || !this.timeScale) return;
    if (!this.probabilityData) return;
    
    // Update animation
    if (this.isAnimating) {
      const elapsed = performance.now() - this.animationStartTime;
      this.animationProgress = Math.min(1, elapsed / this.animationDuration);
      
      if (this.animationProgress >= 1) {
        this.isAnimating = false;
      }
    }
    
    ctx.save();
    
    // Clip to chart area
    ctx.beginPath();
    ctx.rect(x, y, width, height);
    ctx.clip();
    
    // Render probability cone
    this.renderCone(ctx, x, y, width, height);
    
    // Render hover tooltip if needed
    if (this.isHovering && this.hoveredPoint) {
      this.renderTooltip(ctx, x, y, width, height);
    }
    
    ctx.restore();
  }
  
  /**
   * Render the probability cone/fan
   */
  renderCone(ctx, x, y, width, height) {
    const data = this.probabilityData;
    if (!data || !data.percentiles) return;
    
    // Create gradient effect by rendering filled regions between percentile pairs
    const percentilePairs = [
      [0.99, 0.95],
      [0.95, 0.90],
      [0.90, 0.75],
      [0.75, 0.50],
      [0.50, 0.25],
      [0.25, 0.10],
      [0.10, 0.05],
      [0.05, 0.01]
    ];
    
    for (let p = 0; p < percentilePairs.length; p++) {
      const [upper, lower] = percentilePairs[p];
      
      if (!data.percentiles[upper] || !data.percentiles[lower]) continue;
      
      // Calculate opacity based on distance from median
      const distanceFromMedian = Math.abs(0.5 - (upper + lower) / 2);
      const opacity = (0.3 - distanceFromMedian * 0.4) * this.animationProgress;
      
      ctx.fillStyle = `rgba(${this.coneColor.r}, ${this.coneColor.g}, ${this.coneColor.b}, ${opacity})`;
      
      ctx.beginPath();
      
      // Draw upper percentile line
      for (let i = 0; i < data.times.length; i++) {
        const time = data.times[i];
        const price = data.percentiles[upper][i];
        
        if (isNaN(price)) continue;
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        if (i === 0) {
          ctx.moveTo(px, py);
        } else {
          ctx.lineTo(px, py);
        }
      }
      
      // Draw lower percentile line in reverse
      for (let i = data.times.length - 1; i >= 0; i--) {
        const time = data.times[i];
        const price = data.percentiles[lower][i];
        
        if (isNaN(price)) continue;
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        ctx.lineTo(px, py);
      }
      
      ctx.closePath();
      ctx.fill();
    }
    
    // Draw median line (50th percentile) with emphasis
    if (data.percentiles[0.50]) {
      ctx.strokeStyle = `rgba(${this.coneColor.r}, ${this.coneColor.g}, ${this.coneColor.b}, ${0.8 * this.animationProgress})`;
      ctx.lineWidth = 2;
      ctx.setLineDash([5, 3]);
      
      ctx.beginPath();
      
      for (let i = 0; i < data.times.length; i++) {
        const time = data.times[i];
        const price = data.percentiles[0.50][i];
        
        if (isNaN(price)) continue;
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        if (i === 0) {
          ctx.moveTo(px, py);
        } else {
          ctx.lineTo(px, py);
        }
      }
      
      ctx.stroke();
      ctx.setLineDash([]);
    }
  }
  
  /**
   * Handle mouse move for interactive tooltips
   */
  onMouseMove(mouseX, mouseY) {
    this.mouseX = mouseX;
    this.mouseY = mouseY;
    
    // Find closest time point
    if (this.probabilityData && this.timeScale) {
      const time = this.timeScale.xToTime(mouseX);
      
      // Find closest time in data
      let closestIndex = 0;
      let minDiff = Infinity;
      
      for (let i = 0; i < this.probabilityData.times.length; i++) {
        const diff = Math.abs(this.probabilityData.times[i] - time);
        if (diff < minDiff) {
          minDiff = diff;
          closestIndex = i;
        }
      }
      
      // Check if mouse is within cone area
      if (this.priceScale) {
        const price = this.priceScale.yToPrice(mouseY);
        const percentiles = this.probabilityData.percentiles;
        
        const p99 = percentiles[0.99][closestIndex];
        const p01 = percentiles[0.01][closestIndex];
        
        if (price >= p01 && price <= p99) {
          this.isHovering = true;
          this.hoveredPoint = {
            time: this.probabilityData.times[closestIndex],
            price: price,
            index: closestIndex,
            percentiles: {}
          };
          
          // Store all percentile values at this time
          for (const level of this.probabilityLevels) {
            this.hoveredPoint.percentiles[level] = percentiles[level][closestIndex];
          }
        } else {
          this.isHovering = false;
          this.hoveredPoint = null;
        }
      }
    }
  }
  
  /**
   * Render interactive tooltip
   */
  renderTooltip(ctx, x, y, width, height) {
    if (!this.hoveredPoint) return;
    
    const point = this.hoveredPoint;
    
    // Calculate probability at hover price
    const probability = this.calculateProbabilityAtPrice(
      point.price,
      point.percentiles
    );
    
    // Tooltip dimensions
    const tooltipWidth = 180;
    const tooltipHeight = 100;
    const padding = 10;
    
    // Position tooltip (avoid edges)
    let tooltipX = this.mouseX + 15;
    let tooltipY = this.mouseY - tooltipHeight / 2;
    
    if (tooltipX + tooltipWidth > x + width - padding) {
      tooltipX = this.mouseX - tooltipWidth - 15;
    }
    
    if (tooltipY < y + padding) {
      tooltipY = y + padding;
    } else if (tooltipY + tooltipHeight > y + height - padding) {
      tooltipY = y + height - tooltipHeight - padding;
    }
    
    // Draw tooltip background
    ctx.fillStyle = 'rgba(0, 0, 0, 0.9)';
    ctx.strokeStyle = 'rgba(100, 149, 237, 0.5)';
    ctx.lineWidth = 1;
    
    ctx.beginPath();
    ctx.roundRect(tooltipX, tooltipY, tooltipWidth, tooltipHeight, 4);
    ctx.fill();
    ctx.stroke();
    
    // Draw tooltip content
    ctx.fillStyle = '#ffffff';
    ctx.font = '12px monospace';
    
    const lines = [
      `Time: ${new Date(point.time).toLocaleTimeString()}`,
      `Price: $${point.price.toFixed(2)}`,
      `Probability: ${(probability * 100).toFixed(1)}%`,
      '',
      `P99: $${point.percentiles[0.99].toFixed(2)}`,
      `P50: $${point.percentiles[0.50].toFixed(2)}`,
      `P01: $${point.percentiles[0.01].toFixed(2)}`
    ];
    
    let lineY = tooltipY + 15;
    for (const line of lines) {
      ctx.fillText(line, tooltipX + 8, lineY);
      lineY += 14;
    }
  }
  
  /**
   * Calculate approximate probability at a given price
   */
  calculateProbabilityAtPrice(price, percentiles) {
    // Simple linear interpolation between percentiles
    for (let i = 0; i < this.probabilityLevels.length - 1; i++) {
      const upperLevel = this.probabilityLevels[i];
      const lowerLevel = this.probabilityLevels[i + 1];
      const upperPrice = percentiles[upperLevel];
      const lowerPrice = percentiles[lowerLevel];
      
      if (price <= upperPrice && price >= lowerPrice) {
        // Interpolate probability
        const t = (price - lowerPrice) / (upperPrice - lowerPrice);
        return lowerLevel + t * (upperLevel - lowerLevel);
      }
    }
    
    // Outside range
    if (price > percentiles[0.99]) return 0.99;
    if (price < percentiles[0.01]) return 0.01;
    
    return 0.5; // Default
  }
  
  /**
   * Check if needs animation frame
   */
  needsAnimation() {
    return this.isAnimating;
  }
  
  /**
   * Clear data
   */
  clear() {
    this.probabilityData = null;
    this.hoveredPoint = null;
    this.isHovering = false;
    this.isAnimating = false;
  }
  
  /**
   * Dispose resources
   */
  dispose() {
    this.clear();
    this.tooltipCanvas = null;
    this.tooltipCtx = null;
    this.priceScale = null;
    this.timeScale = null;
  }
}