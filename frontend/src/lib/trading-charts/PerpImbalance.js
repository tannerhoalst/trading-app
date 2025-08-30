// PerpImbalance.js
import { BaseIndicator } from './BaseIndicator.js';

export class PerpImbalance extends BaseIndicator {
  constructor(options = {}) {
    super(options);
    
    this.imbKey = options.imbKey || 'imb';
    this.oiKey = options.oiKey || 'oi';
    this.oiActualKey = options.oiActualKey || 'oi_actual';
    
    this.lineColor = options.lineColor || '#fff';
    this.lineWidth = options.lineWidth || 1;
    
    // TimeScale reference (will be set by ChartCanvas)
    this.timeScale = options.timeScale || null;
  }

  getRelativeColor(imb) {
    // imb is already 0-100 from backend
    const clampedImb = Math.max(0, Math.min(100, imb));
    
    if (clampedImb > 50) {
      // Long heavy (green spectrum)
      const intensity = (clampedImb - 50) / 50;
      const green = Math.floor(100 + intensity * 155);
      return `rgb(0, ${green}, 0)`;
    } else {
      // Short heavy (red spectrum)  
      const intensity = (50 - clampedImb) / 50;
      const red = Math.floor(100 + intensity * 155);
      return `rgb(${red}, 0, 0)`;
    }
  }

  /**
   * Render directly to the canvas
   */
  renderDirect(ctx, width, height, panTimeOffset) {
    if (this.data.length === 0 || !this.timeScale) return;
    
    // Use TimeScale for positioning
    const barWidth = this.timeScale.getBarWidth();
    
    // Use our own data length
    const dataLength = this.data.length;
    
    // Draw imbalance background colors
    for (let i = 0; i < dataLength; i++) {
      const point = this.data[i];
      if (!point) continue;
      const imb = point[this.imbKey] || 50;
      
      // Use TimeScale to get x position
      const x = this.timeScale.indexToX(i);
      if (x === null) continue;
      
      // Draw column background (centered on x position)
      ctx.fillStyle = this.getRelativeColor(imb);
      ctx.fillRect(x - barWidth/2, 0, barWidth, height);
    }
    
    // Draw OI line
    ctx.save();
    ctx.strokeStyle = this.lineColor;
    ctx.lineWidth = this.lineWidth;
    ctx.beginPath();
    
    let firstPoint = true;
    
    for (let i = 0; i < dataLength; i++) {
      const point = this.data[i];
      if (!point) continue;
      const oi = point[this.oiKey] || 50; // Already normalized 0-100
      
      // Use TimeScale to get x position
      const x = this.timeScale.indexToX(i);
      if (x === null) continue;
      
      const y = height * (1 - oi / 100);
      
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
    
    // Get current values
    let currentOI = 50;
    let currentActualOI = 0;
    
    if (this.data.length > 0) {
      const lastPoint = this.data[this.data.length - 1];
      currentOI = lastPoint[this.oiKey] || 50;
      currentActualOI = lastPoint[this.oiActualKey] || 0;
    }
    
    // Render OI percentage scale
    ctx.save();
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Draw percentage labels (0%, 25%, 50%, 75%, 100%)
    const percentages = [0, 25, 50, 75, 100];
    for (const pct of percentages) {
      const yPos = y + height * (1 - pct / 100);
      ctx.fillText(`${pct}%`, x + width - 5, yPos);
    }
    
    // Draw current OI value box
    const currentY = y + height * (1 - currentOI / 100);
    
    ctx.fillStyle = '#4bffb5';
    ctx.fillRect(x, currentY - 10, width, 20);
    
    ctx.fillStyle = '#000';
    ctx.font = 'bold 11px monospace';
    const displayValue = currentActualOI > 0 
      ? `${currentOI.toFixed(0)}% (${(currentActualOI / 1e6).toFixed(1)}M)`
      : `${currentOI.toFixed(0)}%`;
    ctx.fillText(displayValue, x + width - 5, currentY);
    
    ctx.restore();
  }
}