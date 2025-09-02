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
   * Generate "nice" round numbers for the axis
   */
  generateNiceNumbers(min, max, targetCount = 5) {
    const range = max - min;
    if (range <= 0) return [min];
    
    // Calculate raw step size
    const rawStep = range / (targetCount - 1);
    
    // Find the order of magnitude
    const magnitude = Math.pow(10, Math.floor(Math.log10(rawStep)));
    
    // Calculate normalized step (between 1 and 10)
    const normalizedStep = rawStep / magnitude;
    
    // Round to nice values (1, 2, 2.5, 5, 10)
    let niceStep;
    if (normalizedStep <= 1) niceStep = 1;
    else if (normalizedStep <= 2) niceStep = 2;
    else if (normalizedStep <= 2.5) niceStep = 2.5;
    else if (normalizedStep <= 5) niceStep = 5;
    else niceStep = 10;
    
    niceStep *= magnitude;
    
    // Calculate nice min and max
    const niceMin = Math.floor(min / niceStep) * niceStep;
    const niceMax = Math.ceil(max / niceStep) * niceStep;
    
    // Generate tick values
    const ticks = [];
    for (let value = niceMin; value <= niceMax; value += niceStep) {
      if (value >= min && value <= max) {
        ticks.push(value);
      }
    }
    
    // Ensure we have at least min and max
    if (ticks.length === 0 || ticks[0] > min) {
      ticks.unshift(min);
    }
    if (ticks[ticks.length - 1] < max) {
      ticks.push(max);
    }
    
    return ticks;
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
      if (bar.openInterest !== null && bar.openInterest !== undefined && bar.openInterest > 0) {
        if (bar.openInterest < oiMin) oiMin = bar.openInterest;
        if (bar.openInterest > oiMax) oiMax = bar.openInterest;
      }
    }
    
    // Also include the current/latest bar to ensure it's always in range
    const currentBar = this.dataSeries.getLastBar();
    if (currentBar && currentBar.openInterest !== null && currentBar.openInterest !== undefined && currentBar.openInterest > 0) {
      if (currentBar.openInterest < oiMin || oiMin === Infinity) oiMin = currentBar.openInterest;
      if (currentBar.openInterest > oiMax || oiMax === -Infinity) oiMax = currentBar.openInterest;
    }
    
    // Add some padding to the OI range (5% on each side) for better visibility
    if (oiMin !== Infinity && oiMax !== -Infinity) {
      const oiRange = oiMax - oiMin;
      const padding = oiRange * 0.05 || oiMax * 0.01; // 5% padding or 1% of max if range is 0
      oiMin = Math.max(0, oiMin - padding);
      oiMax = oiMax + padding;
    }
    
    // Handle case where no data
    if (imbMin === Infinity || imbMax === -Infinity) {
      imbMin = -1000000;
      imbMax = 1000000;
    }
    // Don't use defaults for OI - only render if we have actual data
    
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
          `rgba(255, 0, 0, ${opacity})` :      // Pure red for positive (perps overbought)
          `rgba(0, 255, 255, ${opacity})`;     // Pure cyan for negative (perps oversold)
        
        ctx.fillStyle = color;
        ctx.fillRect(xPos - barWidth/2, y, barWidth, height);
      }
    }
    
    // Only render OI line if we have valid data range
    if (isFinite(oiMin) && isFinite(oiMax) && oiMin < oiMax) {
      // Render OI line for visible data
      ctx.strokeStyle = '#ffffff';
      ctx.lineWidth = 1;
      ctx.beginPath();
      
      let firstPoint = true;
      let lastValidY = null;
      for (let i = 0; i < data.length; i++) {
        const bar = data[i];
        if (bar.openInterest === null || bar.openInterest === undefined || isNaN(bar.openInterest) || bar.openInterest <= 0) continue;
        
        const actualIndex = startIndex + i;
        const xPos = this.timeScale.indexToX(actualIndex);
        if (xPos === null || xPos === undefined) continue;
        
        // Calculate relative OI (0-100)
        const relOI = ((bar.openInterest - oiMin) / (oiMax - oiMin)) * 100;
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
    }
    
    ctx.restore();
    
    // Draw midline (zero line for imbalance)
    const midY = y + height / 2;
    ctx.save();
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
    
    // Use the passed-in oiMin and oiMax values
    let actualOiMin = oiMin;
    let actualOiMax = oiMax;
    
    // If no valid range passed, don't render Y-axis labels
    if (!isFinite(actualOiMin) || !isFinite(actualOiMax) || actualOiMin >= actualOiMax) {
      return;
    }
    
    // Generate nice round numbers for the axis
    const ticks = this.generateNiceNumbers(actualOiMin, actualOiMax, 5);
    
    // Labels for OI
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Draw ticks and grid lines
    const chartWidth = this.width - this.yAxisWidth;
    const fontSize = 10;
    const halfTextHeight = fontSize / 2;
    
    // Get current bar for skipping labels near current value
    const currentBar = this.dataSeries.getLastBar();
    let currentY = null;
    if (currentBar && currentBar.openInterest !== null && currentBar.openInterest !== undefined && currentBar.openInterest > 0) {
      // Ensure current OI is within the range (it should be after our min/max calculation)
      const clampedOI = Math.max(actualOiMin, Math.min(actualOiMax, currentBar.openInterest));
      const currentRelPos = (clampedOI - actualOiMin) / (actualOiMax - actualOiMin);
      currentY = y + height * (1 - currentRelPos);
    }
    
    ticks.forEach(oiValue => {
      const relativePos = (oiValue - actualOiMin) / (actualOiMax - actualOiMin);
      let yPos = y + height * (1 - relativePos);
      
      // Clamp Y position to keep text within bounds
      yPos = Math.max(y + halfTextHeight, Math.min(y + height - halfTextHeight, yPos));
      
      // Skip if too close to current value box
      if (currentY !== null && Math.abs(yPos - currentY) < 15) return;
      
      // Draw grid line
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.05)';
      ctx.lineWidth = 0.5;
      ctx.setLineDash([2, 4]);
      ctx.beginPath();
      ctx.moveTo(x - chartWidth, yPos);
      ctx.lineTo(x - 3, yPos);
      ctx.stroke();
      ctx.setLineDash([]);
      
      // Draw tick mark
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(x, yPos);
      ctx.lineTo(x + 3, yPos);
      ctx.stroke();
      
      // Format and draw label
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
      
      ctx.fillStyle = '#666';
      ctx.fillText(text, x + width - 5, yPos);
    });
    
    // Current OI value box - draw AFTER tick labels so it appears on top
    // Find the most recent OI value (current bar or last bar with OI data)
    let oiValueToShow = null;
    let imbalanceForColor = null;
    
    if (currentBar) {
      if (currentBar.openInterest !== null && currentBar.openInterest !== undefined && currentBar.openInterest > 0) {
        oiValueToShow = currentBar.openInterest;
        imbalanceForColor = currentBar.perpImbalance;
      } else {
        // Fall back to the last bar with valid OI data from the data series
        const allBars = this.dataSeries?.data || [];
        for (let i = allBars.length - 1; i >= 0; i--) {
          const bar = allBars[i];
          if (bar.openInterest !== null && bar.openInterest !== undefined && bar.openInterest > 0) {
            oiValueToShow = bar.openInterest;
            imbalanceForColor = currentBar.perpImbalance || bar.perpImbalance; // Use current imbalance if available
            break;
          }
        }
      }
    }
    
    if (oiValueToShow !== null) {
      // Calculate Y position based on actual OI range
      // Clamp to ensure it's always visible even if slightly outside range
      const clampedOI = Math.max(actualOiMin, Math.min(actualOiMax, oiValueToShow));
      const oiRange = actualOiMax - actualOiMin;
      const relativePos = oiRange === 0 ? 0.5 : (clampedOI - actualOiMin) / oiRange;
      const boxY = y + height * (1 - relativePos);
      
      // Determine box color based on current perp imbalance
      let boxColor = '#4bffb5'; // Default green
      if (imbalanceForColor !== null && imbalanceForColor !== undefined) {
        // Use the same colors as the background but fully opaque for the box
        boxColor = imbalanceForColor >= 0 ? '#ff0000' : '#00ffff';  // Pure red for overbought, pure cyan for oversold
      }
      
      // Draw the box with triangle pointer
      const boxHeight = 20;
      const boxYAdjusted = boxY - boxHeight / 2;
      const triangleSize = 6;
      
      // Draw the box
      ctx.fillStyle = boxColor;
      ctx.fillRect(x + triangleSize, boxYAdjusted, width - triangleSize, boxHeight);
      
      // Draw triangle pointer on the left side
      ctx.beginPath();
      ctx.moveTo(x + triangleSize, boxYAdjusted);
      ctx.lineTo(x, boxY);
      ctx.lineTo(x + triangleSize, boxYAdjusted + boxHeight);
      ctx.closePath();
      ctx.fill();
      
      // Draw the text
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      
      // Format current OI value
      const currentText = oiValueToShow >= 1000000000 ?
        (oiValueToShow / 1000000000).toFixed(2) + 'B' :
        oiValueToShow >= 1000000 ?
        (oiValueToShow / 1000000).toFixed(2) + 'M' :
        oiValueToShow >= 1000 ?
        (oiValueToShow / 1000).toFixed(1) + 'K' :
        Math.round(oiValueToShow).toString();
      
      ctx.fillText(currentText, x + width / 2 + triangleSize / 2, boxY);
    }
  }
  
  /**
   * Render empty Y-axis when no data
   */
  renderEmptyYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Don't show any labels when there's no data
  }
}