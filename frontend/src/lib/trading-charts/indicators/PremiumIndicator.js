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
    // Always clear background first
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
    
    const { data, fromIndex } = visibleData;
    const startIndex = fromIndex || 0; // Use fromIndex, fallback to 0
    const barWidth = this.timeScale.getBarWidth();
    const midY = y + height / 2;
    
    // Find min/max premium for scaling from visible data
    let minPremium = Infinity;
    let maxPremium = -Infinity;
    
    for (const bar of data) {
      if (bar.premium !== null && bar.premium !== undefined) {
        // Check if these are actual decimal values (around 1.0) or percentages
        const premiumValue = bar.premium;
        if (premiumValue < minPremium) minPremium = premiumValue;
        if (premiumValue > maxPremium) maxPremium = premiumValue;
      }
    }
    
    // If no valid data or values look like percentages (0-100), use defaults
    if (minPremium === Infinity || maxPremium === -Infinity) {
      minPremium = 0.998;
      maxPremium = 1.002;
    } else if (minPremium > 10 || maxPremium > 10) {
      // Values are likely stored as 0-100, convert to decimal
      // This shouldn't happen if we're storing actual values
      console.warn('Premium values appear to be percentages, not decimals');
      minPremium = 0.998;
      maxPremium = 1.002;
    }
    
    // Calculate max deviation from 1.0
    const maxDeviation = Math.max(Math.abs(minPremium - 1.0), Math.abs(maxPremium - 1.0));
    
    // Render premium bars for visible data
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      // Skip bars with no premium data or invalid premium (0.0 from backend indicates no spot price)
      if (bar.premium === null || bar.premium === undefined || bar.premium <= 0.0) continue;
      
      const actualIndex = startIndex + i;
      const xPos = this.timeScale.indexToX(actualIndex);
      if (xPos === null || xPos === undefined) continue;
      
      // Calculate deviation from 1.0
      const deviation = bar.premium - 1.0;
      
      // Skip bars with exactly zero deviation only if maxDeviation is very small
      // (this handles the case where premium is exactly 1.0 but still valid data)
      if (Math.abs(deviation) < 0.000001 && maxDeviation < 0.000001) continue;
      
      // Normalize to -1 to 1 range
      const normalized = maxDeviation === 0 ? 0 : deviation / maxDeviation;
      
      // Calculate Y position
      const barY = midY - (normalized * height * 0.45); // Use 45% of height above/below center
      
      // Determine color
      ctx.fillStyle = deviation >= 0 ? this.upColor : this.downColor;
      
      // Draw bar - ensure minimum height for visibility
      const barHeight = Math.max(1, Math.abs(barY - midY)); // Minimum 1 pixel height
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
   * Render Y-axis with actual premium decimal values
   */
  renderYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Get visible data from TimeScale
    const visibleData = this.timeScale.getVisibleData();
    if (!visibleData || !visibleData.data) return;
    
    // Get actual premium values from visible data
    let minPremium = Infinity;
    let maxPremium = -Infinity;
    
    for (const bar of visibleData.data) {
      if (bar.premium !== null && bar.premium !== undefined) {
        // Get actual premium values (should be like 0.9999, 1.0001, etc)
        const rawPremium = bar.premium;
        if (rawPremium < minPremium) minPremium = rawPremium;
        if (rawPremium > maxPremium) maxPremium = rawPremium;
      }
    }
    
    // If no data, use defaults centered around 1.0
    if (minPremium === Infinity || maxPremium === -Infinity) {
      minPremium = 0.998;
      maxPremium = 1.002;
    }
    
    // Calculate max deviation from 1.0 to ensure symmetric scale
    const maxDeviation = Math.max(Math.abs(minPremium - 1.0), Math.abs(maxPremium - 1.0));
    
    // Labels - centered around 1.0
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Show actual decimal values centered around 1.0
    const steps = 4; // Even number to have 1.0 in the middle
    const fontSize = 10;
    const halfTextHeight = fontSize / 2;
    
    for (let i = 0; i <= steps; i++) {
      // Calculate value symmetrically around 1.0
      const deviation = maxDeviation * (1 - 2 * i / steps);
      const value = 1.0 + deviation;
      let yPos = y + height * (i / steps);
      
      // Clamp Y position to keep text within bounds
      yPos = Math.max(y + halfTextHeight, Math.min(y + height - halfTextHeight, yPos));
      
      // Format to show full decimal precision (like 0.999919 or 1.000101)
      const text = value.toFixed(6);
      ctx.fillText(text, x + width - 5, yPos);
    }
    
    // Draw 1.0 line marker
    const oneY = y + height / 2;
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.3)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(x, oneY);
    ctx.lineTo(x + 10, oneY);
    ctx.stroke();
    
    // Current premium value box with triangle pointer
    const lastBar = this.dataSeries.getLastBar();
    if (lastBar && lastBar.premium !== null && lastBar.premium !== undefined) {
      const deviation = lastBar.premium - 1.0;
      // Use the maxDeviation we calculated above for consistent scale
      const normalized = maxDeviation === 0 ? 0 : deviation / maxDeviation;
      // Position based on symmetric scale around 1.0
      const currentY = y + height / 2 - (normalized * height / 2);
      const boxHeight = 20;
      const boxY = currentY - boxHeight / 2;
      const triangleSize = 6;
      
      // Draw the box - use brighter versions of premium bar colors for better contrast
      ctx.fillStyle = deviation >= 0 ? '#ff5252' : '#4bffb5';  // Red for positive premium, green for negative
      ctx.fillRect(x + triangleSize, boxY, width - triangleSize, boxHeight);
      
      // Draw triangle pointer on the left side
      ctx.beginPath();
      ctx.moveTo(x + triangleSize, boxY);
      ctx.lineTo(x, currentY);
      ctx.lineTo(x + triangleSize, boxY + boxHeight);
      ctx.closePath();
      ctx.fill();
      
      // Draw value text inside the box
      ctx.fillStyle = '#000';
      ctx.font = 'bold 10px monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      
      // Show actual decimal value
      const text = lastBar.premium.toFixed(6);
      ctx.fillText(text, x + width / 2 + triangleSize / 2, currentY);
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
    
    // Show default scale centered around 1.0
    const steps = 5;
    const minPremium = 0.998;
    const maxPremium = 1.002;
    
    for (let i = 0; i <= steps; i++) {
      const value = minPremium + (maxPremium - minPremium) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      const text = value.toFixed(6);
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
  }
}