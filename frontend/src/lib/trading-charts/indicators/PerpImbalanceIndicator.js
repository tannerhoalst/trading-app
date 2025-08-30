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
    if (!this.dataSeries || !this.timeScale || this.dataSeries.length === 0) {
      return;
    }
    
    // Save context
    ctx.save();
    
    // Clear background
    ctx.fillStyle = '#000';
    ctx.fillRect(x, y, width, height);
    
    // Set up clipping
    const chartWidth = width - (this.showYAxis ? this.yAxisWidth : 0);
    ctx.beginPath();
    ctx.rect(x, y, chartWidth, height);
    ctx.clip();
    
    // Get data
    const data = this.dataSeries.data;
    const barWidth = this.timeScale.getBarWidth();
    
    // First pass: find min/max for scaling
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
    
    // Calculate max absolute imbalance for symmetric scaling
    const maxAbsImb = Math.max(Math.abs(imbMin), Math.abs(imbMax));
    
    // Render imbalance as background colors
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      if (bar.perpImbalance === null || bar.perpImbalance === undefined) continue;
      
      const xPos = this.timeScale.indexToX(i);
      if (xPos === null) continue;
      
      // Calculate relative imbalance (-1 to 1)
      const relImb = maxAbsImb === 0 ? 0 : bar.perpImbalance / maxAbsImb;
      
      // Color based on imbalance
      const color = this.getImbalanceColor(relImb);
      ctx.fillStyle = color;
      ctx.fillRect(xPos - barWidth/2, y, barWidth, height);
    }
    
    // Render OI line
    ctx.strokeStyle = '#ffffff';
    ctx.lineWidth = 1;
    ctx.beginPath();
    
    let firstPoint = true;
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      if (bar.openInterest === null || bar.openInterest === undefined) continue;
      
      const xPos = this.timeScale.indexToX(i);
      if (xPos === null) continue;
      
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
    ctx.stroke();
    
    ctx.restore();
    
    // Render Y-axis
    if (this.showYAxis) {
      this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, oiMin, oiMax);
    }
  }
  
  /**
   * Get color based on imbalance value
   */
  getImbalanceColor(relImb) {
    // relImb is -1 to 1, convert to 0-100
    const imb = (relImb + 1) * 50;
    
    if (imb > 50) {
      // Long heavy (green spectrum)
      const intensity = (imb - 50) / 50;
      const green = Math.floor(100 + intensity * 155);
      return `rgb(0, ${green}, 0)`;
    } else {
      // Short heavy (red spectrum)  
      const intensity = (50 - imb) / 50;
      const red = Math.floor(100 + intensity * 155);
      return `rgb(${red}, 0, 0)`;
    }
  }
  
  /**
   * Render Y-axis with OI values
   */
  renderYAxis(ctx, x, y, width, height, oiMin, oiMax) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Labels for OI
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const oiValue = oiMin + (oiMax - oiMin) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      
      // Format OI value
      const text = oiValue >= 1000000 ? 
        (oiValue / 1000000).toFixed(1) + 'M' :
        oiValue >= 1000 ?
        (oiValue / 1000).toFixed(0) + 'K' :
        Math.round(oiValue).toString();
      
      ctx.fillText(text, x + width - 5, yPos);
    }
    
    // Current OI value box
    const lastBar = this.dataSeries.getLastBar();
    if (lastBar && lastBar.openInterest !== null) {
      const relOI = oiMax <= oiMin ? 50 : ((lastBar.openInterest - oiMin) / (oiMax - oiMin)) * 100;
      const currentY = y + height * (1 - relOI / 100);
      
      ctx.fillStyle = '#4bffb5';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      
      const currentText = lastBar.openInterest >= 1000000 ?
        (lastBar.openInterest / 1000000).toFixed(2) + 'M' :
        lastBar.openInterest >= 1000 ?
        (lastBar.openInterest / 1000).toFixed(1) + 'K' :
        Math.round(lastBar.openInterest).toString();
      
      ctx.fillText(currentText, x + width - 5, currentY);
    }
  }
}