// Premium.js
import { BaseIndicator } from './BaseIndicator.js';

export class Premium extends BaseIndicator {
  constructor(options = {}) {
    super(options);
    
    this.valueKey = options.valueKey || 'raw';
    this.actualPremiumKey = options.actualPremiumKey || 'premium_actual';
    
    this.upColor = options.upColor || '#651319';
    this.downColor = options.downColor || '#196513';
    this.candleWidth = options.candleWidth || 1;
    
    // For scaling
    this.maxAbsPremium = 0.001; // 0.1%
    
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
    const midY = height / 2;
    
    // Use our own data length
    const dataLength = this.data.length;
    
    // Recalculate max absolute premium
    this.maxAbsPremium = 0.001;
    for (const point of this.data) {
      const actualPremium = point[this.actualPremiumKey] || 1.0;
      const value = actualPremium - 1.0;
      if (Math.abs(value) > this.maxAbsPremium) {
        this.maxAbsPremium = Math.abs(value);
      }
    }
    
    // Draw premium candles
    for (let i = 0; i < dataLength; i++) {
      const point = this.data[i];
      if (!point) continue;
      // Try to get actual premium value, fallback to raw value
      let actualPremium = point[this.actualPremiumKey];
      if (actualPremium === undefined || actualPremium === null) {
        // If no actual premium, try to use raw value (which might be relative)
        const raw = point[this.valueKey] || 0;
        // If raw is already relative (0-100), convert back to actual
        actualPremium = raw > 10 ? 1 + (raw - 50) / 5000 : 1 + raw;
      }
      const value = actualPremium - 1.0; // Deviation from 1.0
      
      // Use TimeScale to get x position
      const x = this.timeScale.indexToX(i);
      if (x === null) continue;
      
      // Calculate Y position - positive premium above midline, negative below
      const normalizedValue = value / this.maxAbsPremium; // -1 to 1
      const y = midY - (normalizedValue * midY * 0.9); // Use 90% of available space
      
      // Draw candle-like bar
      ctx.fillStyle = value >= 0 ? this.upColor : this.downColor;
      
      // Use bar width from TimeScale with small gap
      const drawWidth = Math.max(1, barWidth * 0.8); // 80% width for gap
      
      if (value >= 0) {
        // Positive premium - draw from midline up
        ctx.fillRect(x - drawWidth/2, y, drawWidth, midY - y);
      } else {
        // Negative premium - draw from midline down
        ctx.fillRect(x - drawWidth/2, midY, drawWidth, y - midY);
      }
    }
    
    // Draw zero line
    ctx.save();
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 2]);
    ctx.beginPath();
    ctx.moveTo(0, midY);
    ctx.lineTo(width, midY);
    ctx.stroke();
    ctx.restore();
  }
  
  /**
   * Process and add a new point
   */
  processAndDrawNewPoint(point) {
    // Just add the point, rendering happens in renderDirect
    const actualPremium = point[this.actualPremiumKey] || 1.0;
    const value = actualPremium - 1.0;
    if (Math.abs(value) > this.maxAbsPremium) {
      this.maxAbsPremium = Math.abs(value);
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
    let currentPremium = 0;
    if (this.data.length > 0) {
      const lastPoint = this.data[this.data.length - 1];
      const actualPremium = lastPoint[this.actualPremiumKey] || 1.0;
      currentPremium = (actualPremium - 1.0) * 100; // Convert to percentage
    }
    
    // Render scale labels
    ctx.save();
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    // Draw percentage labels
    const maxPct = this.maxAbsPremium * 100;
    const labels = [
      { value: maxPct, y: y },
      { value: maxPct / 2, y: y + height * 0.25 },
      { value: 0, y: y + height / 2 },
      { value: -maxPct / 2, y: y + height * 0.75 },
      { value: -maxPct, y: y + height }
    ];
    
    for (const label of labels) {
      ctx.fillText(`${label.value.toFixed(2)}%`, x + width - 5, label.y);
    }
    
    // Draw current value box
    const normalizedCurrent = currentPremium / (this.maxAbsPremium * 100);
    const currentY = y + height / 2 - (normalizedCurrent * height * 0.45);
    
    ctx.fillStyle = currentPremium >= 0 ? '#ff4976' : '#4bffb5';
    ctx.fillRect(x, currentY - 10, width, 20);
    
    ctx.fillStyle = '#000';
    ctx.font = 'bold 11px monospace';
    ctx.fillText(`${currentPremium.toFixed(3)}%`, x + width - 5, currentY);
    
    ctx.restore();
  }
}