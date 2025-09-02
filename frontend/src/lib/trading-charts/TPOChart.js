/**
 * TPOChart.js - Time Price Opportunity (Market Profile) Chart Component
 * 
 * Visualizes market structure using 30-minute periods labeled A-Z
 * Shows where the market spent the most time at each price level
 */

export class TPOChart {
  constructor(config = {}) {
    this.config = {
      width: config.width || 200,
      height: config.height || 400,
      rightMargin: config.rightMargin || 10,
      leftPadding: config.leftPadding || 10,
      fontSize: config.fontSize || 10,
      letterWidth: config.letterWidth || 8,
      rowHeight: config.rowHeight || 14,
      
      // Colors
      backgroundColor: config.backgroundColor || '#0a0a0a',
      gridColor: config.gridColor || '#1a1a1a',
      textColor: config.textColor || '#888',
      pocColor: config.pocColor || '#FFD700',
      valueAreaColor: config.valueAreaColor || 'rgba(100, 100, 255, 0.1)',
      valueAreaBorderColor: config.valueAreaBorderColor || 'rgba(100, 100, 255, 0.3)',
      ibColor: config.ibColor || 'rgba(255, 165, 0, 0.2)',
      ibBorderColor: config.ibBorderColor || 'rgba(255, 165, 0, 0.5)',
      
      // Session colors (matching ChartHeader)
      asiaColor: 'rgba(255, 215, 0, 0.8)',  // Gold
      londonColor: 'rgba(0, 191, 255, 0.8)', // Blue
      nyColor: 'rgba(50, 205, 50, 0.8)',     // Green
      overlapColor: 'rgba(255, 0, 255, 0.8)', // Magenta for overlap
    };
    
    // Data storage
    this.tpoData = null;
    this.fullProfile = null;
    this.priceScale = null;
    
    // Canvas setup
    this.canvas = null;
    this.ctx = null;
    this.isInitialized = false;
    
    // Animation
    this.animationFrame = null;
    this.needsRender = false;
  }
  
  /**
   * Initialize the TPO chart with a canvas element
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
   * Update TPO data from WebSocket message
   */
  updateTPO(data) {
    this.tpoData = {
      poc: data.poc,
      valueAreaHigh: data.value_area_high,
      valueAreaLow: data.value_area_low,
      ibHigh: data.ib_high,
      ibLow: data.ib_low,
      currentPeriod: data.current_period,
      splitProfile: data.split_profile || false
    };
    
    this.scheduleRender();
  }
  
  /**
   * Update full TPO profile data
   */
  updateFullProfile(data) {
    // Handle different data structures from backend
    if (data.profile) {
      this.fullProfile = {
        sessionStart: data.session_start,
        poc: data.profile.poc,
        valueAreaHigh: data.profile.vah,
        valueAreaLow: data.profile.val,
        ibHigh: data.profile.ibh,
        ibLow: data.profile.ibl,
        currentPeriod: data.profile.period || data.current_period,
        levels: data.profile.levels || []
      };
    } else {
      // Direct data structure
      this.fullProfile = {
        sessionStart: data.session_start,
        poc: data.poc,
        valueAreaHigh: data.value_area_high || data.vah,
        valueAreaLow: data.value_area_low || data.val,
        ibHigh: data.ib_high || data.ibh,
        ibLow: data.ib_low || data.ibl,
        currentPeriod: data.current_period || data.period,
        levels: data.levels || []
      };
    }
    
    // Sort levels by price for efficient rendering
    if (this.fullProfile.levels && this.fullProfile.levels.length > 0) {
      this.fullProfile.levels.sort((a, b) => b.p - a.p);
    }
    
    this.scheduleRender();
  }
  
  /**
   * Get session color based on period letter or hour
   */
  getSessionColor(letterOrHour) {
    let hourUTC;
    
    if (typeof letterOrHour === 'string') {
      // Convert letter to hour (A=0:00, B=0:30, etc.)
      const periodIndex = letterOrHour.charCodeAt(0) - 'A'.charCodeAt(0);
      hourUTC = periodIndex * 0.5; // Each letter is 30 minutes
    } else {
      hourUTC = letterOrHour;
    }
    
    const inAsia = hourUTC >= 0 && hourUTC < 9;
    const inLondon = hourUTC >= 8 && hourUTC < 17;
    const inNY = hourUTC >= 13 && hourUTC < 22;
    
    if (inAsia && inLondon) return this.config.overlapColor;
    else if (inLondon && inNY) return 'rgba(0, 255, 255, 0.8)'; // Cyan for London/NY overlap
    else if (inAsia) return this.config.asiaColor;
    else if (inLondon) return this.config.londonColor;
    else if (inNY) return this.config.nyColor;
    else return this.config.textColor;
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
    
    // Draw background
    this.ctx.fillStyle = this.config.backgroundColor;
    this.ctx.fillRect(0, 0, this.config.width, this.config.height);
    
    if (!this.priceScale || !this.fullProfile) {
      // Draw placeholder text
      this.ctx.fillStyle = this.config.textColor;
      this.ctx.font = `${this.config.fontSize}px monospace`;
      this.ctx.textAlign = 'center';
      this.ctx.fillText('Waiting for TPO data...', this.config.width / 2, this.config.height / 2);
      return;
    }
    
    // Draw value area background
    this.drawValueArea();
    
    // Draw initial balance area
    this.drawInitialBalance();
    
    // Draw TPO letters at each price level
    this.drawTPOLevels();
    
    // Draw POC line
    this.drawPOC();
    
    // Draw period indicator
    this.drawPeriodIndicator();
    
    // Draw grid lines
    this.drawGrid();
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
    this.ctx.fillRect(0, vahY, this.config.width, height);
    
    // Border
    this.ctx.strokeStyle = this.config.valueAreaBorderColor;
    this.ctx.lineWidth = 1;
    this.ctx.setLineDash([5, 3]);
    this.ctx.strokeRect(0, vahY, this.config.width, height);
    this.ctx.setLineDash([]);
  }
  
  /**
   * Draw initial balance area
   */
  drawInitialBalance() {
    if (!this.fullProfile) return;
    
    const ibhY = this.priceToY(this.fullProfile.ibHigh);
    const iblY = this.priceToY(this.fullProfile.ibLow);
    const height = iblY - ibhY;
    
    // Fill
    this.ctx.fillStyle = this.config.ibColor;
    this.ctx.fillRect(0, ibhY, this.config.width - this.config.rightMargin, height);
    
    // Border
    this.ctx.strokeStyle = this.config.ibBorderColor;
    this.ctx.lineWidth = 2;
    this.ctx.beginPath();
    this.ctx.moveTo(0, ibhY);
    this.ctx.lineTo(this.config.width - this.config.rightMargin, ibhY);
    this.ctx.moveTo(0, iblY);
    this.ctx.lineTo(this.config.width - this.config.rightMargin, iblY);
    this.ctx.stroke();
    
    // Label
    this.ctx.fillStyle = this.config.ibBorderColor;
    this.ctx.font = `bold ${this.config.fontSize}px monospace`;
    this.ctx.textAlign = 'right';
    this.ctx.fillText('IB', this.config.width - 2, ibhY - 2);
  }
  
  /**
   * Draw TPO levels with letters or blocks based on available data
   */
  drawTPOLevels() {
    if (!this.fullProfile || !this.fullProfile.levels) return;
    
    // Find max TPO count for scaling
    let maxTPO = 0;
    for (const level of this.fullProfile.levels) {
      if (level.t > maxTPO) maxTPO = level.t;
    }
    
    const maxWidth = this.config.width - this.config.rightMargin - this.config.leftPadding;
    
    for (const level of this.fullProfile.levels) {
      const y = this.priceToY(level.p);
      
      // Skip if outside visible area
      if (y < 0 || y > this.config.height) continue;
      
      // Check if we have letter data
      if (level.letters && level.letters.length > 0) {
        // Draw individual letters
        this.ctx.font = `${this.config.fontSize}px monospace`;
        let xOffset = this.config.leftPadding;
        
        for (let i = 0; i < level.letters.length; i++) {
          const letter = level.letters[i];
          const color = this.getSessionColor(letter);
          
          this.ctx.fillStyle = color;
          this.ctx.fillText(letter, xOffset, y + 3);
          xOffset += this.config.letterWidth;
          
          // Wrap if needed
          if (xOffset > this.config.width - this.config.rightMargin - this.config.letterWidth) {
            break; // Stop if we run out of space
          }
        }
      } else {
        // Fallback to bar visualization
        const barWidth = (level.t / maxTPO) * maxWidth;
        const barHeight = Math.max(2, this.config.rowHeight - 2);
        
        // Determine color based on TPO count relative to max
        const intensity = level.t / maxTPO;
        let color;
        if (level.p === this.fullProfile.poc) {
          color = this.config.pocColor;
        } else if (intensity > 0.7) {
          color = 'rgba(100, 200, 255, 0.8)'; // High activity
        } else if (intensity > 0.4) {
          color = 'rgba(100, 200, 255, 0.5)'; // Medium activity
        } else {
          color = 'rgba(100, 200, 255, 0.3)'; // Low activity
        }
        
        // Draw TPO bar
        this.ctx.fillStyle = color;
        this.ctx.fillRect(this.config.leftPadding, y - barHeight / 2, barWidth, barHeight);
        
        // Draw TPO count text for significant levels
        if (level.t > maxTPO * 0.3) {
          this.ctx.fillStyle = this.config.textColor;
          this.ctx.font = `${this.config.fontSize - 2}px monospace`;
          this.ctx.textAlign = 'left';
          this.ctx.fillText(level.t.toString(), this.config.leftPadding + barWidth + 3, y + 2);
        }
      }
    }
  }
  
  /**
   * Draw Point of Control line
   */
  drawPOC() {
    if (!this.fullProfile) return;
    
    const y = this.priceToY(this.fullProfile.poc);
    
    // Draw thick POC line
    this.ctx.strokeStyle = this.config.pocColor;
    this.ctx.lineWidth = 2;
    this.ctx.beginPath();
    this.ctx.moveTo(0, y);
    this.ctx.lineTo(this.config.width, y);
    this.ctx.stroke();
    
    // POC label
    this.ctx.fillStyle = this.config.pocColor;
    this.ctx.font = `bold ${this.config.fontSize}px monospace`;
    this.ctx.textAlign = 'right';
    this.ctx.fillText('POC', this.config.width - 2, y - 2);
  }
  
  /**
   * Draw current period indicator
   */
  drawPeriodIndicator() {
    if (!this.fullProfile) return;
    
    const x = this.config.width - this.config.rightMargin - 30;
    const y = 20;
    
    // Background
    this.ctx.fillStyle = 'rgba(0, 0, 0, 0.7)';
    this.ctx.fillRect(x - 5, y - 15, 35, 20);
    
    // Current period letter
    this.ctx.fillStyle = this.getSessionColor(this.fullProfile.currentPeriod);
    this.ctx.font = `bold 14px monospace`;
    this.ctx.textAlign = 'center';
    this.ctx.fillText(this.fullProfile.currentPeriod, x + 12, y);
  }
  
  /**
   * Draw grid lines
   */
  drawGrid() {
    this.ctx.strokeStyle = this.config.gridColor;
    this.ctx.lineWidth = 0.5;
    
    // Vertical line separating TPO from price axis
    const x = this.config.width - this.config.rightMargin;
    this.ctx.beginPath();
    this.ctx.moveTo(x, 0);
    this.ctx.lineTo(x, this.config.height);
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
   * Generate demo TPO data for testing
   */
  generateDemoData() {
    if (!this.priceScale) return;
    
    const priceRange = this.priceScale.maxPrice - this.priceScale.minPrice;
    const priceStep = priceRange / 50; // 50 price levels
    const midPrice = (this.priceScale.maxPrice + this.priceScale.minPrice) / 2;
    
    const levels = [];
    const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
    
    // Generate bell curve distribution
    for (let i = 0; i < 50; i++) {
      const price = this.priceScale.minPrice + (i * priceStep);
      const distFromMid = Math.abs(price - midPrice);
      const normalizedDist = distFromMid / (priceRange / 2);
      
      // Bell curve formula for TPO count
      const tpoCount = Math.max(1, Math.floor(20 * Math.exp(-(normalizedDist * normalizedDist) * 4)));
      
      // Generate letter sequence
      const letterList = [];
      for (let j = 0; j < Math.min(tpoCount, 26); j++) {
        letterList.push(letters[j % 26]);
      }
      
      levels.push({
        p: price,
        t: tpoCount,
        letters: letterList
      });
    }
    
    // Find POC (highest TPO count)
    let maxTPO = 0;
    let pocPrice = midPrice;
    for (const level of levels) {
      if (level.t > maxTPO) {
        maxTPO = level.t;
        pocPrice = level.p;
      }
    }
    
    // Calculate value area (70% of volume)
    const totalTPO = levels.reduce((sum, l) => sum + l.t, 0);
    const targetTPO = totalTPO * 0.7;
    let accumulatedTPO = 0;
    let vahPrice = pocPrice;
    let valPrice = pocPrice;
    
    // Sort by distance from POC
    const sortedLevels = [...levels].sort((a, b) => 
      Math.abs(a.p - pocPrice) - Math.abs(b.p - pocPrice)
    );
    
    for (const level of sortedLevels) {
      accumulatedTPO += level.t;
      if (level.p > vahPrice) vahPrice = level.p;
      if (level.p < valPrice) valPrice = level.p;
      if (accumulatedTPO >= targetTPO) break;
    }
    
    this.fullProfile = {
      sessionStart: Date.now() - 6 * 3600000, // 6 hours ago
      poc: pocPrice,
      valueAreaHigh: vahPrice,
      valueAreaLow: valPrice,
      ibHigh: midPrice + priceRange * 0.05,
      ibLow: midPrice - priceRange * 0.05,
      currentPeriod: 'M', // Middle of day
      levels: levels
    };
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
    this.tpoData = null;
    this.fullProfile = null;
  }
}