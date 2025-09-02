/**
 * VolumeProfile.js - Volume Profile Chart Component
 * 
 * Displays horizontal volume histogram at price levels
 * Shows buy/sell volume distribution and identifies high/low volume nodes
 */

export class VolumeProfile {
  constructor(config = {}) {
    this.config = {
      width: config.width || 150,
      height: config.height || 400,
      leftMargin: config.leftMargin || 10,
      rightPadding: config.rightPadding || 5,
      
      // Display modes
      mode: config.mode || 'split', // 'split', 'total', 'delta'
      showHVN: config.showHVN !== false,
      showLVN: config.showLVN !== false,
      showPOC: config.showPOC !== false,
      showValueArea: config.showValueArea !== false,
      
      // Colors
      backgroundColor: config.backgroundColor || 'transparent',
      buyVolumeColor: config.buyVolumeColor || 'rgba(38, 166, 154, 0.6)',
      sellVolumeColor: config.sellVolumeColor || 'rgba(239, 83, 80, 0.6)',
      totalVolumeColor: config.totalVolumeColor || 'rgba(100, 100, 100, 0.5)',
      pocColor: config.pocColor || '#FFD700',
      pocLineWidth: config.pocLineWidth || 2,
      valueAreaColor: config.valueAreaColor || 'rgba(100, 100, 255, 0.1)',
      valueAreaBorderColor: config.valueAreaBorderColor || 'rgba(100, 100, 255, 0.3)',
      hvnColor: config.hvnColor || 'rgba(0, 255, 0, 0.3)',
      lvnColor: config.lvnColor || 'rgba(255, 0, 0, 0.3)',
      gridColor: config.gridColor || '#1a1a1a',
      textColor: config.textColor || '#888',
      fontSize: config.fontSize || 10,
      
      // Histogram settings
      barGap: config.barGap || 1,
      minBarHeight: config.minBarHeight || 2,
      roundedCorners: config.roundedCorners !== false,
      cornerRadius: config.cornerRadius || 2,
    };
    
    // Data storage
    this.profileData = null;
    this.fullProfile = null;
    this.priceScale = null;
    this.maxVolume = 0;
    
    // Canvas setup
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
    
    // Animation
    this.animationFrame = null;
    this.needsRender = false;
    this.animationProgress = 0;
    this.targetProgress = 1;
    this.animationSpeed = 0.1;
  }
  
  /**
   * Initialize the volume profile with a canvas element
   */
  init(canvas, priceScale) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.priceScale = priceScale;
    this.isInitialized = true;
    
    // Set canvas size
    this.resize(this.config.width, this.config.height);
    
    // Generate demo data if no real data available
    if (!this.fullProfile) {
      this.generateDemoData();
    }
    
    // Initial render
    this.render();
  }
  
  /**
   * Update volume profile data from WebSocket message
   */
  updateProfile(data) {
    this.profileData = {
      poc: data.poc,
      valueAreaHigh: data.value_area_high,
      valueAreaLow: data.value_area_low,
      totalVolume: data.total_volume,
      hvn: data.high_volume_nodes || [],
      lvn: data.low_volume_nodes || []
    };
    
    this.scheduleRender();
  }
  
  /**
   * Update full volume profile data
   */
  updateFullProfile(data) {
    // Handle different data structures from backend
    if (data.profile) {
      this.fullProfile = {
        periodStart: data.period_start,
        poc: data.profile.poc,
        valueAreaHigh: data.profile.vah,
        valueAreaLow: data.profile.val,
        hvn: data.profile.hvn || [],
        lvn: data.profile.lvn || [],
        nodes: data.profile.nodes || []
      };
    } else {
      // Direct data structure
      this.fullProfile = {
        periodStart: data.period_start,
        poc: data.poc,
        valueAreaHigh: data.value_area_high || data.vah,
        valueAreaLow: data.value_area_low || data.val,
        hvn: data.high_volume_nodes || data.hvn || [],
        lvn: data.low_volume_nodes || data.lvn || [],
        nodes: data.nodes || data.levels || []
      };
    }
    
    // Calculate max volume for scaling
    this.maxVolume = 0;
    if (this.fullProfile.nodes && this.fullProfile.nodes.length > 0) {
      for (const node of this.fullProfile.nodes) {
        // Handle different node structures
        const volume = node.v || node.volume || node.total_volume || 0;
        if (volume > this.maxVolume) {
          this.maxVolume = volume;
        }
      }
      
      // Sort nodes by price for efficient rendering
      this.fullProfile.nodes.sort((a, b) => {
        const priceA = a.p || a.price || 0;
        const priceB = b.p || b.price || 0;
        return priceB - priceA;
      });
    }
    
    // Reset animation
    this.animationProgress = 0;
    this.scheduleRender();
  }
  
  /**
   * Schedule a render on the next animation frame
   */
  scheduleRender() {
    if (!this.needsRender) {
      this.needsRender = true;
      if (this.animationFrame) {
        cancelAnimationFrame(this.animationFrame);
      }
      this.animationFrame = requestAnimationFrame(() => this.render());
    }
  }
  
  /**
   * Main render function
   */
  render() {
    if (!this.isInitialized || !this.ctx) return;
    
    this.needsRender = false;
    
    // Clear canvas
    this.ctx.clearRect(0, 0, this.config.width, this.config.height);
    
    // Draw background if specified
    if (this.config.backgroundColor !== 'transparent') {
      this.ctx.fillStyle = this.config.backgroundColor;
      this.ctx.fillRect(0, 0, this.config.width, this.config.height);
    }
    
    if (!this.priceScale || !this.fullProfile) {
      // Draw placeholder text
      this.ctx.fillStyle = this.config.textColor;
      this.ctx.font = `${this.config.fontSize}px monospace`;
      this.ctx.textAlign = 'center';
      this.ctx.fillText('Waiting for volume data...', this.config.width / 2, this.config.height / 2);
      return;
    }
    
    // Animate bars
    if (this.animationProgress < this.targetProgress) {
      this.animationProgress = Math.min(
        this.targetProgress,
        this.animationProgress + this.animationSpeed
      );
      this.scheduleRender();
    }
    
    // Draw components in order
    if (this.config.showValueArea) {
      this.drawValueArea();
    }
    
    if (this.config.showHVN) {
      this.drawHighVolumeNodes();
    }
    
    if (this.config.showLVN) {
      this.drawLowVolumeNodes();
    }
    
    // Draw volume bars
    this.drawVolumeBars();
    
    if (this.config.showPOC) {
      this.drawPOC();
    }
    
    // Draw border
    this.drawBorder();
  }
  
  /**
   * Draw value area shading
   */
  drawValueArea() {
    if (!this.fullProfile) return;
    
    const vahY = this.priceToY(this.fullProfile.valueAreaHigh);
    const valY = this.priceToY(this.fullProfile.valueAreaLow);
    const height = valY - vahY;
    
    // Fill
    this.ctx.fillStyle = this.config.valueAreaColor;
    this.ctx.fillRect(this.config.leftMargin, vahY, this.config.width - this.config.leftMargin, height);
    
    // Border
    this.ctx.strokeStyle = this.config.valueAreaBorderColor;
    this.ctx.lineWidth = 1;
    this.ctx.setLineDash([5, 3]);
    this.ctx.beginPath();
    this.ctx.moveTo(this.config.leftMargin, vahY);
    this.ctx.lineTo(this.config.width, vahY);
    this.ctx.moveTo(this.config.leftMargin, valY);
    this.ctx.lineTo(this.config.width, valY);
    this.ctx.stroke();
    this.ctx.setLineDash([]);
  }
  
  /**
   * Draw high volume nodes
   */
  drawHighVolumeNodes() {
    if (!this.fullProfile || !this.fullProfile.hvn) return;
    
    this.ctx.fillStyle = this.config.hvnColor;
    
    for (const price of this.fullProfile.hvn) {
      const y = this.priceToY(price);
      const height = this.config.minBarHeight * 2;
      
      this.ctx.fillRect(
        this.config.leftMargin,
        y - height / 2,
        this.config.width - this.config.leftMargin,
        height
      );
    }
  }
  
  /**
   * Draw low volume nodes
   */
  drawLowVolumeNodes() {
    if (!this.fullProfile || !this.fullProfile.lvn) return;
    
    this.ctx.fillStyle = this.config.lvnColor;
    
    for (const price of this.fullProfile.lvn) {
      const y = this.priceToY(price);
      const height = this.config.minBarHeight;
      
      this.ctx.fillRect(
        this.config.leftMargin,
        y - height / 2,
        this.config.width - this.config.leftMargin,
        height
      );
    }
  }
  
  /**
   * Draw volume bars
   */
  drawVolumeBars() {
    if (!this.fullProfile || !this.fullProfile.nodes) return;
    
    const barWidth = this.config.width - this.config.leftMargin - this.config.rightPadding;
    
    for (const node of this.fullProfile.nodes) {
      // Handle different node structures
      const price = node.p || node.price || 0;
      const totalVolume = node.v || node.volume || node.total_volume || 0;
      const buyVolume = node.bv || node.buy_volume || 0;
      const sellVolume = node.sv || node.sell_volume || 0;
      const delta = node.d || node.delta || (buyVolume - sellVolume);
      
      const y = this.priceToY(price);
      
      // Skip if outside visible area
      if (y < -10 || y > this.config.height + 10) continue;
      
      // Calculate bar dimensions
      const volumeRatio = this.maxVolume > 0 ? totalVolume / this.maxVolume : 0;
      const width = barWidth * volumeRatio * this.animationProgress;
      
      if (width < 1) continue;
      
      // Calculate bar height based on price tick size
      const priceTickSize = this.getPriceTickSize();
      const barHeight = Math.max(this.config.minBarHeight, priceTickSize - this.config.barGap);
      
      // Draw based on mode
      if (this.config.mode === 'split' && (buyVolume > 0 || sellVolume > 0)) {
        // Split mode: show buy and sell volumes
        const totalNodeVolume = buyVolume + sellVolume;
        const buyRatio = totalNodeVolume > 0 ? buyVolume / totalNodeVolume : 0.5;
        const buyWidth = width * buyRatio;
        const sellWidth = width * (1 - buyRatio);
        
        // Draw buy volume
        this.ctx.fillStyle = this.config.buyVolumeColor;
        this.drawBar(this.config.leftMargin, y - barHeight / 2, buyWidth, barHeight);
        
        // Draw sell volume
        this.ctx.fillStyle = this.config.sellVolumeColor;
        this.drawBar(this.config.leftMargin + buyWidth, y - barHeight / 2, sellWidth, barHeight);
        
      } else if (this.config.mode === 'delta' && delta !== 0) {
        // Delta mode: show volume delta
        const deltaRatio = Math.abs(delta) / this.maxVolume;
        const deltaWidth = barWidth * deltaRatio * this.animationProgress;
        
        this.ctx.fillStyle = delta > 0 ? this.config.buyVolumeColor : this.config.sellVolumeColor;
        this.drawBar(this.config.leftMargin, y - barHeight / 2, deltaWidth, barHeight);
        
      } else {
        // Total mode: show total volume
        this.ctx.fillStyle = this.config.totalVolumeColor;
        this.drawBar(this.config.leftMargin, y - barHeight / 2, width, barHeight);
      }
    }
  }
  
  /**
   * Draw a single bar with optional rounded corners
   */
  drawBar(x, y, width, height) {
    if (width < 1 || height < 1) return;
    
    if (this.config.roundedCorners && this.config.cornerRadius > 0) {
      const radius = Math.min(this.config.cornerRadius, height / 2, width / 2);
      
      this.ctx.beginPath();
      this.ctx.moveTo(x + radius, y);
      this.ctx.lineTo(x + width - radius, y);
      this.ctx.arcTo(x + width, y, x + width, y + radius, radius);
      this.ctx.lineTo(x + width, y + height - radius);
      this.ctx.arcTo(x + width, y + height, x + width - radius, y + height, radius);
      this.ctx.lineTo(x + radius, y + height);
      this.ctx.arcTo(x, y + height, x, y + height - radius, radius);
      this.ctx.lineTo(x, y + radius);
      this.ctx.arcTo(x, y, x + radius, y, radius);
      this.ctx.closePath();
      this.ctx.fill();
    } else {
      this.ctx.fillRect(x, y, width, height);
    }
  }
  
  /**
   * Draw Point of Control line
   */
  drawPOC() {
    if (!this.fullProfile || !this.fullProfile.poc) return;
    
    const y = this.priceToY(this.fullProfile.poc);
    
    // Check if POC is in visible range
    if (y < 0 || y > this.config.height) return;
    
    // Draw POC line
    this.ctx.strokeStyle = this.config.pocColor;
    this.ctx.lineWidth = this.config.pocLineWidth;
    this.ctx.setLineDash([5, 3]);
    this.ctx.beginPath();
    this.ctx.moveTo(this.config.leftMargin, y);
    this.ctx.lineTo(this.config.width, y);
    this.ctx.stroke();
    this.ctx.setLineDash([]);
    
    // POC label with background
    this.ctx.fillStyle = 'rgba(0, 0, 0, 0.7)';
    this.ctx.fillRect(0, y - 10, 30, 14);
    
    this.ctx.fillStyle = this.config.pocColor;
    this.ctx.font = `bold ${this.config.fontSize}px monospace`;
    this.ctx.textAlign = 'left';
    this.ctx.fillText('POC', 2, y + 2);
  }
  
  /**
   * Draw border
   */
  drawBorder() {
    this.ctx.strokeStyle = this.config.gridColor;
    this.ctx.lineWidth = 0.5;
    
    // Vertical line separating volume profile from main chart
    this.ctx.beginPath();
    this.ctx.moveTo(this.config.width - 1, 0);
    this.ctx.lineTo(this.config.width - 1, this.config.height);
    this.ctx.stroke();
  }
  
  /**
   * Convert price to Y coordinate
   */
  priceToY(price) {
    if (!this.priceScale) return 0;
    
    // Use the main chart's price scale for alignment
    const range = this.priceScale.maxPrice - this.priceScale.minPrice;
    const ratio = (this.priceScale.maxPrice - price) / range;
    return ratio * this.config.height;
  }
  
  /**
   * Calculate price tick size in pixels
   */
  getPriceTickSize() {
    if (!this.priceScale) return this.config.minBarHeight;
    
    // Calculate pixel distance for minimum price increment
    const priceIncrement = this.calculatePriceIncrement();
    const range = this.priceScale.maxPrice - this.priceScale.minPrice;
    const pixelsPerPrice = this.config.height / range;
    
    return Math.max(this.config.minBarHeight, priceIncrement * pixelsPerPrice);
  }
  
  /**
   * Calculate appropriate price increment based on range
   */
  calculatePriceIncrement() {
    if (!this.priceScale) return 1;
    
    const range = this.priceScale.maxPrice - this.priceScale.minPrice;
    
    if (range < 10) return 0.1;
    if (range < 100) return 1;
    if (range < 1000) return 10;
    if (range < 10000) return 50;
    return 100;
  }
  
  /**
   * Set display mode
   */
  setMode(mode) {
    if (['split', 'total', 'delta'].includes(mode)) {
      this.config.mode = mode;
      this.scheduleRender();
    }
  }
  
  /**
   * Toggle visibility of components
   */
  setVisibility(component, visible) {
    switch (component) {
      case 'hvn':
        this.config.showHVN = visible;
        break;
      case 'lvn':
        this.config.showLVN = visible;
        break;
      case 'poc':
        this.config.showPOC = visible;
        break;
      case 'valueArea':
        this.config.showValueArea = visible;
        break;
    }
    this.scheduleRender();
  }
  
  /**
   * Resize the chart
   */
  resize(width, height) {
    this.config.width = width;
    this.config.height = height;
    
    if (this.canvas) {
      const dpr = window.devicePixelRatio || 1;
      this.canvas.width = width * dpr;
      this.canvas.height = height * dpr;
      this.canvas.style.width = `${width}px`;
      this.canvas.style.height = `${height}px`;
      
      this.ctx = this.canvas.getContext('2d');
      this.ctx.scale(dpr, dpr);
    }
    
    this.scheduleRender();
  }
  
  /**
   * Generate demo volume profile data for testing
   */
  generateDemoData() {
    if (!this.priceScale) return;
    
    const priceRange = this.priceScale.maxPrice - this.priceScale.minPrice;
    const priceStep = priceRange / 40; // 40 price levels
    const midPrice = (this.priceScale.maxPrice + this.priceScale.minPrice) / 2;
    
    const nodes = [];
    
    // Generate volume distribution with some randomness
    for (let i = 0; i < 40; i++) {
      const price = this.priceScale.minPrice + (i * priceStep);
      const distFromMid = Math.abs(price - midPrice);
      const normalizedDist = distFromMid / (priceRange / 2);
      
      // Bell curve with some randomness for realistic look
      const baseVolume = 1000000 * Math.exp(-(normalizedDist * normalizedDist) * 3);
      const randomFactor = 0.7 + Math.random() * 0.6; // 70% to 130%
      const totalVolume = Math.floor(baseVolume * randomFactor);
      
      // Split into buy/sell with slight bias
      const buyRatio = 0.45 + Math.random() * 0.1; // 45% to 55%
      const buyVolume = Math.floor(totalVolume * buyRatio);
      const sellVolume = totalVolume - buyVolume;
      
      nodes.push({
        p: price,
        v: totalVolume,
        bv: buyVolume,
        sv: sellVolume,
        d: buyVolume - sellVolume
      });
    }
    
    // Find POC (highest volume node)
    let maxVolume = 0;
    let pocPrice = midPrice;
    for (const node of nodes) {
      if (node.v > maxVolume) {
        maxVolume = node.v;
        pocPrice = node.p;
      }
    }
    
    // Calculate value area (70% of volume)
    const totalVolume = nodes.reduce((sum, n) => sum + n.v, 0);
    const targetVolume = totalVolume * 0.7;
    let accumulatedVolume = 0;
    let vahPrice = pocPrice;
    let valPrice = pocPrice;
    
    // Sort by distance from POC
    const sortedNodes = [...nodes].sort((a, b) => 
      Math.abs(a.p - pocPrice) - Math.abs(b.p - pocPrice)
    );
    
    for (const node of sortedNodes) {
      accumulatedVolume += node.v;
      if (node.p > vahPrice) vahPrice = node.p;
      if (node.p < valPrice) valPrice = node.p;
      if (accumulatedVolume >= targetVolume) break;
    }
    
    // Identify HVN and LVN
    const hvnThreshold = maxVolume * 0.7;
    const lvnThreshold = maxVolume * 0.2;
    const hvn = nodes.filter(n => n.v > hvnThreshold).map(n => n.p);
    const lvn = nodes.filter(n => n.v < lvnThreshold).map(n => n.p);
    
    this.fullProfile = {
      periodStart: Date.now() - 24 * 3600000, // 24 hours ago
      poc: pocPrice,
      valueAreaHigh: vahPrice,
      valueAreaLow: valPrice,
      hvn: hvn.slice(0, 3), // Top 3 HVN
      lvn: lvn.slice(0, 3), // Top 3 LVN
      nodes: nodes
    };
    
    // Update max volume for scaling
    this.maxVolume = maxVolume;
  }
  
  /**
   * Clean up resources
   */
  dispose() {
    if (this.animationFrame) {
      cancelAnimationFrame(this.animationFrame);
    }
    this.isInitialized = false;
    this.canvas = null;
    this.ctx = null;
    this.profileData = null;
    this.fullProfile = null;
  }
}