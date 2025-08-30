/**
 * TapeSpeedIndicator.js
 * Tape speed indicator using the unified data model
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';

export class TapeSpeedIndicator extends IndicatorRenderer {
  constructor(options = {}) {
    super({
      type: 'line',
      field: 'tapeSpeed',
      color: options.color || '#ffffff',
      lineWidth: options.lineWidth || 1,
      showYAxis: true,
      yAxisWidth: options.rightMargin || 80,
      autoScale: true,
      ...options
    });
    
    this.name = 'Tape Speed';
  }
  
  /**
   * Calculate relative value from raw tape speed
   */
  calculateRelativeValue(rawValue, min, max) {
    if (max <= min) return 50;
    return Math.max(0, Math.min(100, ((rawValue - min) / (max - min)) * 100));
  }
  
  /**
   * Override getVisibleBars to process tape speed values
   */
  getVisibleBars() {
    const data = this.dataSeries.data;
    const result = [];
    
    // First pass: get min/max for relative calculation
    let min = Infinity;
    let max = -Infinity;
    
    for (const bar of data) {
      const value = bar[this.field];
      if (value !== null && value !== undefined) {
        if (value < min) min = value;
        if (value > max) max = value;
      }
    }
    
    // Second pass: create visible bars with relative values
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      const rawValue = bar[this.field];
      
      if (rawValue === null || rawValue === undefined) continue;
      
      const xPos = this.timeScale.indexToX(i);
      if (xPos !== null) {
        // Calculate relative value (0-100 scale)
        const relativeValue = this.calculateRelativeValue(rawValue, min, max);
        
        result.push({
          index: i,
          time: bar.time,
          value: relativeValue,
          rawValue: rawValue,
          x: xPos
        });
      }
    }
    
    return result;
  }
  
  /**
   * Override renderYAxis to show actual values
   */
  renderYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Get visible bars for raw value range
    const visibleBars = this.getVisibleBars();
    if (visibleBars.length === 0) return;
    
    // Find raw min/max from visible bars
    let rawMin = Infinity;
    let rawMax = -Infinity;
    for (const bar of visibleBars) {
      if (bar.rawValue < rawMin) rawMin = bar.rawValue;
      if (bar.rawValue > rawMax) rawMax = bar.rawValue;
    }
    
    // Labels
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const rawValue = rawMin + (rawMax - rawMin) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      ctx.fillText(Math.round(rawValue).toString(), x + width - 5, yPos);
    }
    
    // Current value box
    const lastBar = visibleBars[visibleBars.length - 1];
    if (lastBar) {
      const currentY = y + this.valueToY(lastBar.value, height);
      
      ctx.fillStyle = '#4bffb5';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      ctx.fillText(Math.round(lastBar.rawValue).toString(), x + width - 5, currentY);
    }
  }
}