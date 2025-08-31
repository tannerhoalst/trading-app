/**
 * PerpImbalanceIndicator.js
 * Perp imbalance and open interest indicator using unified data model
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';

export class PerpImbalanceIndicator extends IndicatorRenderer {
  constructor(options = {}) {
    super({
      type: 'custom', // We'll override render
      field: 'perpImbalance',
      showYAxis: true,
      yAxisWidth: options.rightMargin || 80,
      ...options
    });
    
    this.name = 'Perp Imbalance / OI';
    this.oiField = 'openInterest';
  }
  
  /**
   * Custom render for imbalance background and OI line
   */
  render(ctx, x, y, width, height) {
    // Always clear the background first
    ctx.fillStyle = '#000';
    ctx.fillRect(x, y, width, height);
    
    if (!this.dataSeries || !this.timeScale || this.dataSeries.length === 0) {
      // Draw empty panel with axis
      if (this.showYAxis) {
        const chartWidth = width - this.yAxisWidth;
        this.renderEmptyYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height);
      }
      return;
    }
    
    // Save context
    ctx.save();
    
    // Set up clipping
    const chartWidth = width - (this.showYAxis ? this.yAxisWidth : 0);
    ctx.beginPath();
    ctx.rect(x, y, chartWidth, height);
    ctx.clip();
    
    // Get visible data from TimeScale
    const visibleData = this.timeScale.getVisibleData();
    if (!visibleData || !visibleData.data || visibleData.data.length === 0) {
      ctx.restore();
      return;
    }
    
    const { data, startIndex } = visibleData;
    const barWidth = this.timeScale.getBarWidth();
    
    // First pass: find min/max for scaling from visible data
    let imbMin = Infinity, imbMax = -Infinity;
    let oiMin = Infinity, oiMax = -Infinity;
    
    for (const bar of data) {
      if (bar.perpImbalance !== null && bar.perpImbalance !== undefined) {
        if (bar.perpImbalance < imbMin) imbMin = bar.perpImbalance;
        if (bar.perpImbalance > imbMax) imbMax = bar.perpImbalance;
      }
      if (bar.openInterest !== null && bar.openInterest !== undefined) {
        if (bar.openInterest < oiMin) oiMin = bar.openInterest;
        if (bar.openInterest > oiMax) oiMax = bar.openInterest;
      }
    }
    
    // Handle case where no data - use reasonable defaults
    if (imbMin === Infinity || imbMax === -Infinity) {
      imbMin = -1000000;
      imbMax = 1000000;
    }
    if (oiMin === Infinity || oiMax === -Infinity) {
      oiMin = 89000;
      oiMax = 90000;
    }
    
    // Calculate max absolute imbalance for symmetric scaling
    const maxAbsImb = Math.max(Math.abs(imbMin), Math.abs(imbMax));
    
    // Render imbalance as background colors for ALL visible bars
    // First, render a default background for bars without data
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      const actualIndex = startIndex + i;
      const xPos = this.timeScale.indexToX(actualIndex);
      if (xPos === null || xPos === undefined) continue;
      
      // Check if this bar has imbalance data
      if (bar.perpImbalance === null || bar.perpImbalance === undefined || isNaN(bar.perpImbalance)) {
        // Render neutral background for bars without data
        ctx.fillStyle = 'rgba(128, 128, 128, 0.05)';
        ctx.fillRect(xPos - barWidth/2, y, barWidth, height);
      } else {
        // Use actual imbalance value
        const imbalanceValue = bar.perpImbalance;
        
        // Normalize imbalance to -1 to 1 range
        const maxAbsValue = Math.max(Math.abs(imbMin), Math.abs(imbMax));
        const normalizedImbalance = maxAbsValue === 0 ? 0 : imbalanceValue / maxAbsValue;
        
        // Calculate opacity - use absolute value and square for better visibility
        const absNormalized = Math.abs(normalizedImbalance);
        const opacity = Math.min(0.8, absNormalized * absNormalized * 0.8 + 0.1); // Min 0.1, max 0.8
        
        // Color based on sign, opacity based on squared value
        const color = imbalanceValue >= 0 ? 
          `rgba(0, 188, 212, ${opacity})` :  // Cyan for positive (long heavy)
          `rgba(255, 82, 82, ${opacity})`;    // Red for negative (short heavy)
        
        ctx.fillStyle = color;
        ctx.fillRect(xPos - barWidth/2, y, barWidth, height);
      }
    }
    
    // Render OI line for visible data
    ctx.strokeStyle = '#ffffff';
    ctx.lineWidth = 1;
    ctx.beginPath();
    
    let firstPoint = true;
    let lastValidY = null;
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      if (bar.openInterest === null || bar.openInterest === undefined || isNaN(bar.openInterest)) continue;
      
      const actualIndex = startIndex + i;
      const xPos = this.timeScale.indexToX(actualIndex);
      if (xPos === null || xPos === undefined) continue;
      
      // Calculate relative OI (0-100)
      const relOI = oiMax <= oiMin ? 50 : ((bar.openInterest - oiMin) / (oiMax - oiMin)) * 100;
      const yPos = y + height * (1 - relOI / 100);
      
      if (firstPoint) {
        ctx.moveTo(xPos, yPos);
        firstPoint = false;
      } else {
        ctx.lineTo(xPos, yPos);
      }
    }
    
    // Only stroke if we have points
    if (!firstPoint) {
      ctx.stroke();
    }
    
    ctx.restore();
    
    // Render Y-axis
    if (this.showYAxis) {
      this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, oiMin, oiMax);
    }
  }
  
  /**
   * Render Y-axis with actual OI values
   */
  renderYAxis(ctx, x, y, width, height, oiMin, oiMax) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Get the last bar to show actual OI values
    const lastBar = this.dataSeries.getLastBar();
    const hasData = lastBar && lastBar.openInterest !== null && lastBar.openInterest !== undefined;
    
    if (!hasData) return;
    
    // Get raw OI values from data
    const visibleData = this.timeScale.getVisibleData();
    if (!visibleData || !visibleData.data) return;
    
    // Find actual min/max OI values (not relative)
    let actualOiMin = Infinity;
    let actualOiMax = -Infinity;
    
    for (const bar of visibleData.data) {
      if (bar.openInterest !== null && bar.openInterest !== undefined) {
        // These should be actual OI values, not relative
        const rawOI = bar.openInterest;
        if (rawOI < actualOiMin) actualOiMin = rawOI;
        if (rawOI > actualOiMax) actualOiMax = rawOI;
      }
    }
    
    // If no valid range, return
    if (actualOiMin === Infinity || actualOiMax === -Infinity) return;
    
    // Labels for OI
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const oiValue = actualOiMin + (actualOiMax - actualOiMin) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      
      // Format OI value - show actual numbers
      let text;
      if (oiValue >= 1000000000) {
        text = (oiValue / 1000000000).toFixed(2) + 'B';
      } else if (oiValue >= 1000000) {
        text = (oiValue / 1000000).toFixed(1) + 'M';
      } else if (oiValue >= 1000) {
        text = (oiValue / 1000).toFixed(0) + 'K';
      } else {
        text = Math.round(oiValue).toString();
      }
      
      ctx.fillText(text, x + width - 5, yPos);
    }
    
    // Current OI value box
    const currentBar = this.dataSeries.getLastBar();
    if (currentBar && currentBar.openInterest !== null && actualOiMin !== Infinity && actualOiMax !== -Infinity) {
      // Calculate Y position based on actual OI range
      const oiRange = actualOiMax - actualOiMin;
      const relativePos = oiRange === 0 ? 0.5 : (currentBar.openInterest - actualOiMin) / oiRange;
      const currentY = y + height * (1 - relativePos);
      
      ctx.fillStyle = '#4bffb5';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      
      const currentText = currentBar.openInterest >= 1000000000 ?
        (currentBar.openInterest / 1000000000).toFixed(2) + 'B' :
        currentBar.openInterest >= 1000000 ?
        (currentBar.openInterest / 1000000).toFixed(2) + 'M' :
        currentBar.openInterest >= 1000 ?
        (currentBar.openInterest / 1000).toFixed(1) + 'K' :
        Math.round(currentBar.openInterest).toString();
      
      ctx.fillText(currentText, x + width - 5, currentY);
    }
  }
  
  /**
   * Render empty Y-axis when no data
   */
  renderEmptyYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Labels
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Show default scale
    const steps = 5;
    const defaultMin = 89000;
    const defaultMax = 90000;
    
    for (let i = 0; i <= steps; i++) {
      const oiValue = defaultMin + (defaultMax - defaultMin) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      
      const text = oiValue >= 1000000 ? 
        (oiValue / 1000000).toFixed(1) + 'M' :
        (oiValue / 1000).toFixed(0) + 'K';
      
      ctx.fillText(text, x + width - 5, yPos);
    }
  }
}