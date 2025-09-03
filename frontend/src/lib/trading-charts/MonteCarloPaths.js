/**
 * MonteCarloPaths.js - Professional Monte Carlo price path visualization
 * 
 * Renders simulated price paths with confidence bands in a visually sophisticated way.
 * Optimized for performance with thousands of paths using Canvas LOD techniques.
 */

export class MonteCarloPaths {
  constructor(config = {}) {
    // Visual configuration
    this.opacity = config.opacity || 0.15;
    this.lineWidth = config.lineWidth || 1;
    this.animationDuration = config.animationDuration || 1000;
    
    // Model-specific colors
    this.modelColors = {
      gbm: { r: 41, g: 98, b: 255 },      // Professional blue
      jump: { r: 255, g: 82, b: 82 },     // Professional red  
      meanReversion: { r: 34, g: 197, b: 94 } // Professional green
    };
    
    // Confidence band colors (gradient from dark to light)
    this.bandColors = {
      p50: 'rgba(41, 98, 255, 0.3)',
      p75: 'rgba(41, 98, 255, 0.2)',
      p90: 'rgba(41, 98, 255, 0.15)',
      p95: 'rgba(41, 98, 255, 0.1)',
      p99: 'rgba(41, 98, 255, 0.05)'
    };
    
    // State
    this.currentPaths = [];
    this.confidenceBands = null;
    this.currentModel = 'gbm';
    this.animationProgress = 0;
    this.animationStartTime = null;
    this.isAnimating = false;
    
    // Performance optimization
    this.pathDecimationFactor = config.pathDecimationFactor || 2;
    this.maxVisiblePaths = config.maxVisiblePaths || 100;
    this.useOffscreenCanvas = true;
    this.offscreenCanvas = null;
    this.offscreenCtx = null;
    
    // Reference to price scale for coordinate transformation
    this.priceScale = null;
    this.timeScale = null;
  }
  
  /**
   * Initialize with chart scales
   */
  init(priceScale, timeScale) {
    this.priceScale = priceScale;
    this.timeScale = timeScale;
    
    // Create offscreen canvas for pre-rendering
    if (this.useOffscreenCanvas && typeof OffscreenCanvas !== 'undefined') {
      this.offscreenCanvas = new OffscreenCanvas(1920, 1080);
      this.offscreenCtx = this.offscreenCanvas.getContext('2d');
    }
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
   * Update Monte Carlo paths data
   */
  updatePaths(data) {
    if (!data || !data.paths) return;
    
    this.currentModel = data.model || 'gbm';
    this.currentPaths = this.processPaths(data.paths);
    this.confidenceBands = data.confidence_bands;
    
    // Start animation
    this.startAnimation();
  }
  
  /**
   * Process paths for optimal rendering
   */
  processPaths(rawPaths) {
    if (!rawPaths || rawPaths.length === 0) return [];
    
    // Limit number of paths for performance
    const pathsToRender = Math.min(rawPaths.length, this.maxVisiblePaths);
    const step = Math.ceil(rawPaths.length / pathsToRender);
    
    const processedPaths = [];
    for (let i = 0; i < rawPaths.length; i += step) {
      const path = rawPaths[i];
      
      // Decimate path points for distant time horizons
      const decimatedPath = this.decimatePath(path);
      processedPaths.push(decimatedPath);
    }
    
    return processedPaths;
  }
  
  /**
   * Decimate path points for performance (LOD technique)
   */
  decimatePath(path) {
    if (!path.values || path.values.length <= 100) return path;
    
    const decimated = {
      values: [],
      times: []
    };
    
    // Keep more detail near the present, less in the future
    const totalPoints = path.values.length;
    
    // First 25% of points - keep all
    const firstQuarter = Math.floor(totalPoints * 0.25);
    for (let i = 0; i < firstQuarter; i++) {
      decimated.values.push(path.values[i]);
      decimated.times.push(path.times[i]);
    }
    
    // Next 25% - keep every other point
    const secondQuarter = Math.floor(totalPoints * 0.5);
    for (let i = firstQuarter; i < secondQuarter; i += 2) {
      decimated.values.push(path.values[i]);
      decimated.times.push(path.times[i]);
    }
    
    // Last 50% - keep every 4th point
    for (let i = secondQuarter; i < totalPoints; i += 4) {
      decimated.values.push(path.values[i]);
      decimated.times.push(path.times[i]);
    }
    
    return decimated;
  }
  
  /**
   * Start fade-in animation
   */
  startAnimation() {
    this.animationStartTime = performance.now();
    this.isAnimating = true;
    this.animationProgress = 0;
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
   * Render Monte Carlo paths
   */
  render(ctx, x, y, width, height) {
    if (!this.priceScale || !this.timeScale) return;
    if (!this.currentPaths || this.currentPaths.length === 0) return;
    
    // Update animation progress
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
    
    // Render confidence bands first (background)
    if (this.confidenceBands) {
      this.renderConfidenceBands(ctx, x, y, width, height);
    }
    
    // Render individual paths
    this.renderPaths(ctx, x, y, width, height);
    
    ctx.restore();
  }
  
  /**
   * Render confidence bands as filled areas
   */
  renderConfidenceBands(ctx, x, y, width, height) {
    const bands = this.confidenceBands;
    if (!bands) return;
    
    // Render bands from widest to narrowest (p99 to p50)
    const bandOrder = ['p99', 'p95', 'p90', 'p75', 'p50'];
    
    for (const band of bandOrder) {
      if (!bands[band] || !bands[band].upper || !bands[band].lower) continue;
      
      const upperBand = bands[band].upper;
      const lowerBand = bands[band].lower;
      
      ctx.fillStyle = this.getBandColor(band);
      ctx.globalAlpha = this.animationProgress * 0.5;
      
      ctx.beginPath();
      
      // Draw upper band line
      for (let i = 0; i < upperBand.length; i++) {
        const time = bands.times[i];
        const price = upperBand[i];
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        if (i === 0) {
          ctx.moveTo(px, py);
        } else {
          ctx.lineTo(px, py);
        }
      }
      
      // Draw lower band line (in reverse)
      for (let i = lowerBand.length - 1; i >= 0; i--) {
        const time = bands.times[i];
        const price = lowerBand[i];
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        ctx.lineTo(px, py);
      }
      
      ctx.closePath();
      ctx.fill();
    }
    
    ctx.globalAlpha = 1;
  }
  
  /**
   * Render individual price paths
   */
  renderPaths(ctx, x, y, width, height) {
    const color = this.modelColors[this.currentModel];
    const totalPaths = this.currentPaths.length;
    
    // Calculate opacity based on number of paths
    const baseOpacity = Math.max(0.05, Math.min(0.3, 1 / Math.sqrt(totalPaths)));
    
    ctx.lineWidth = this.lineWidth;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    
    // Render paths with varying opacity (center paths darker)
    this.currentPaths.forEach((path, pathIndex) => {
      // Calculate distance from median (center)
      const distanceFromCenter = Math.abs(pathIndex - totalPaths / 2) / (totalPaths / 2);
      const pathOpacity = baseOpacity * (1 - distanceFromCenter * 0.5);
      
      ctx.strokeStyle = `rgba(${color.r}, ${color.g}, ${color.b}, ${pathOpacity * this.animationProgress})`;
      
      ctx.beginPath();
      
      for (let i = 0; i < path.values.length; i++) {
        const time = path.times[i];
        const price = path.values[i];
        
        const px = this.timeScale.timeToX(time);
        const py = y + this.priceScale.priceToY(price);
        
        if (i === 0) {
          ctx.moveTo(px, py);
        } else {
          // Use smoother curves for aesthetic appeal
          const prevTime = path.times[i - 1];
          const prevPrice = path.values[i - 1];
          const prevX = this.timeScale.timeToX(prevTime);
          const prevY = y + this.priceScale.priceToY(prevPrice);
          
          const cpx = (prevX + px) / 2;
          const cpy = (prevY + py) / 2;
          
          ctx.quadraticCurveTo(prevX, prevY, cpx, cpy);
        }
      }
      
      ctx.stroke();
    });
  }
  
  /**
   * Get color for confidence band
   */
  getBandColor(band) {
    const color = this.modelColors[this.currentModel];
    const opacity = {
      p50: 0.3,
      p75: 0.2,
      p90: 0.15,
      p95: 0.1,
      p99: 0.05
    }[band] || 0.1;
    
    return `rgba(${color.r}, ${color.g}, ${color.b}, ${opacity})`;
  }
  
  /**
   * Set current model type
   */
  setModel(model) {
    if (this.modelColors[model]) {
      this.currentModel = model;
    }
  }
  
  /**
   * Check if animation is needed
   */
  needsAnimation() {
    return this.isAnimating;
  }
  
  /**
   * Clear paths
   */
  clear() {
    this.currentPaths = [];
    this.confidenceBands = null;
    this.isAnimating = false;
    this.animationProgress = 0;
  }
  
  /**
   * Dispose resources
   */
  dispose() {
    this.clear();
    this.offscreenCanvas = null;
    this.offscreenCtx = null;
    this.priceScale = null;
    this.timeScale = null;
  }
}