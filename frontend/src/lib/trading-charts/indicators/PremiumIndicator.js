/**
 * PremiumIndicator.js
 * Premium indicator using unified data model
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';

export class PremiumIndicator extends IndicatorRenderer {
  constructor(options = {}) {
    super({
      type: 'custom', // We'll override render for histogram style
      field: 'premium',
      showYAxis: true,
      yAxisWidth: options.rightMargin || 80,
      ...options
    });
    
    this.name = 'Premium Index';
    this.upColor = options.upColor || '#651319';
    this.downColor = options.downColor || '#196513';
  }
  
  /**
   * Custom render for premium histogram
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
    const midY = y + height / 2;
    
    // Find min/max premium for scaling
    let minPremium = Infinity;
    let maxPremium = -Infinity;
    
    for (const bar of data) {
      if (bar.premium !== null && bar.premium !== undefined) {
        if (bar.premium < minPremium) minPremium = bar.premium;
        if (bar.premium > maxPremium) maxPremium = bar.premium;
      }
    }
    
    // Calculate max deviation from 1.0
    const maxDeviation = Math.max(Math.abs(minPremium - 1.0), Math.abs(maxPremium - 1.0));
    
    // Render premium bars
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      if (bar.premium === null || bar.premium === undefined) continue;
      
      const xPos = this.timeScale.indexToX(i);
      if (xPos === null) continue;
      
      // Calculate deviation from 1.0
      const deviation = bar.premium - 1.0;
      
      // Normalize to -1 to 1 range
      const normalized = maxDeviation === 0 ? 0 : deviation / maxDeviation;
      
      // Calculate Y position
      const barY = midY - (normalized * height * 0.45); // Use 45% of height above/below center
      
      // Determine color
      ctx.fillStyle = deviation >= 0 ? this.upColor : this.downColor;
      
      // Draw bar
      const barHeight = Math.abs(barY - midY);
      const drawY = Math.min(barY, midY);
      ctx.fillRect(xPos - barWidth * 0.4, drawY, barWidth * 0.8, barHeight);
    }
    
    // Draw zero line
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 2]);
    ctx.beginPath();
    ctx.moveTo(x, midY);
    ctx.lineTo(x + chartWidth, midY);
    ctx.stroke();
    ctx.setLineDash([]);
    
    ctx.restore();
    
    // Render Y-axis
    if (this.showYAxis) {
      this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, minPremium, maxPremium);
    }
  }
  
  /**
   * Render Y-axis with premium percentage
   */
  renderYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Get current data range
    const data = this.dataSeries.data;
    let minPremium = 0.998;
    let maxPremium = 1.002;
    
    for (const bar of data) {
      if (bar.premium !== null && bar.premium !== undefined) {
        if (bar.premium < minPremium) minPremium = bar.premium;
        if (bar.premium > maxPremium) maxPremium = bar.premium;
      }
    }
    
    // Labels
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Show as percentage deviation from 1.0
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const value = minPremium + (maxPremium - minPremium) * (i / steps);
      const percentage = ((value - 1.0) * 100).toFixed(3);
      const yPos = y + height * (1 - i / steps);
      
      const text = percentage >= 0 ? `+${percentage}%` : `${percentage}%`;
      ctx.fillText(text, x + width - 5, yPos);
    }
    
    // Draw 0% line
    const zeroY = y + height / 2;
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.3)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(x, zeroY);
    ctx.lineTo(x + 10, zeroY);
    ctx.stroke();
    
    // Current premium value box
    const lastBar = this.dataSeries.getLastBar();
    if (lastBar && lastBar.premium !== null) {
      const deviation = lastBar.premium - 1.0;
      const maxDeviation = Math.max(Math.abs(minPremium - 1.0), Math.abs(maxPremium - 1.0));
      const normalized = maxDeviation === 0 ? 0 : deviation / maxDeviation;
      const currentY = y + height / 2 - (normalized * height * 0.45);
      
      ctx.fillStyle = deviation >= 0 ? '#26a69a' : '#ef5350';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      
      const percentage = ((lastBar.premium - 1.0) * 100).toFixed(3);
      const text = percentage >= 0 ? `+${percentage}%` : `${percentage}%`;
      ctx.fillText(text, x + width - 5, currentY);
    }
  }
}