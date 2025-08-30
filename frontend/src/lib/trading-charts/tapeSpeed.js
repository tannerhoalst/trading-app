// TapeSpeed.js
import { BaseIndicator } from './BaseIndicator.js';

export class TapeSpeed extends BaseIndicator {
  constructor(options = {}) {
    super(options);
    
    this.valueKey = options.valueKey || 'raw';
    this.lineColor = options.lineColor || '#fff';
    this.lineWidth = options.lineWidth || 1;
    
    // For scaling
    this.maxValue = 1;
    
    // TimeScale reference (will be set by ChartCanvas)
    this.timeScale = options.timeScale || null;
  }

  /**
   * Render directly to the canvas
   */
  renderDirect(ctx, width, height, panTimeOffset) {
    if (this.data.length === 0 || !this.timeScale) return;
    
    // Use TimeScale for positioning
    const barWidth = this.timeScale.getBarWidth();
    
    // Don't limit by timeScale data length - indicators have their own data
    const dataLength = this.data.length;
    
    // Recalculate max value from all data
    this.maxValue = 1;
    for (const point of this.data) {
      const value = point[this.valueKey] || 0;
      if (value > this.maxValue) {
        this.maxValue = value;
      }
    }
    
    // Find first non-zero value for smooth transition
    let firstNonZeroIndex = this.data.findIndex(pt => (pt[this.valueKey] || 0) > 0);
    if (firstNonZeroIndex === -1) firstNonZeroIndex = this.data.length;
    
    // Draw the tape speed line
    ctx.save();
    ctx.strokeStyle = this.lineColor;
    ctx.lineWidth = this.lineWidth;
    ctx.beginPath();
    
    let firstPoint = true;
    
    for (let i = 0; i < dataLength; i++) {
      const point = this.data[i];
      if (!point) continue;
      const value = point[this.valueKey] || 0;
      
      // Use TimeScale to get x position
      const x = this.timeScale.indexToX(i);
      if (x === null) continue;
      
      // Calculate Y position
      let y;
      if (value === 0 && i < firstNonZeroIndex && firstNonZeroIndex > 0) {
        // Smooth transition for leading zeros
        const firstRealValue = this.data[firstNonZeroIndex]?.[this.valueKey] || 0;
        const firstRealY = height * (1 - firstRealValue / this.maxValue);
        const centerY = height / 2;
        
        const progress = (i + 1) / firstNonZeroIndex;
        y = centerY + (firstRealY - centerY) * progress * 0.8;
      } else {
        y = height * (1 - value / this.maxValue);
      }
      
      if (firstPoint) {
        ctx.moveTo(x, y);
        firstPoint = false;
      } else {
        ctx.lineTo(x, y);
      }
    }
    
    ctx.stroke();
    ctx.restore();
  }
  
  /**
   * Process and add a new point
   */
  processAndDrawNewPoint(point) {
    // Just add the point, rendering happens in renderDirect
    const value = point[this.valueKey] || 0;
    if (value > this.maxValue) {
      this.maxValue = value;
    }
  }
  
  /**
   * No longer using offscreen canvas
   */
  updatePixelMapFull() {
    // Empty - rendering happens in renderDirect
  }
  
  /**
   * Override to provide Y-axis rendering
   */
  renderYAxis(ctx, x, y, width, height) {
    if (!this.yAxis) return;
    
    // Get current value
    let currentValue = 0;
    if (this.data.length > 0) {
      const lastPoint = this.data[this.data.length - 1];
      currentValue = lastPoint[this.valueKey] || 0;
    }
    
    // Create scale labels
    const labels = [];
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const value = (this.maxValue * i) / steps;
      const yPos = height - (height * i) / steps;
      labels.push({
        value: value.toFixed(0),
        y: y + yPos
      });
    }
    
    // Render labels
    ctx.save();
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    for (const label of labels) {
      ctx.fillText(label.value, x + width - 5, label.y);
    }
    
    // Render current value box
    if (currentValue > 0) {
      const currentY = y + height * (1 - currentValue / this.maxValue);
      
      ctx.fillStyle = '#4bffb5';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.fillText(currentValue.toFixed(0), x + width - 5, currentY);
    }
    
    ctx.restore();
  }
}