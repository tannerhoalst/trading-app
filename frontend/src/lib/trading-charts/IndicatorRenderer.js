/**
 * IndicatorRenderer.js
 * 
 * Simple, efficient indicator renderer that works with DataSeries
 * Like TradingView's approach - render directly from the unified data
 */

export class IndicatorRenderer {
  constructor(options = {}) {
    this.type = options.type; // 'line', 'histogram', 'area', 'columns'
    this.field = options.field; // Field name in DataSeries
    this.color = options.color || '#ffffff';
    this.lineWidth = options.lineWidth || 1;
    this.fillColor = options.fillColor;
    this.showYAxis = options.showYAxis || false;
    this.yAxisWidth = options.yAxisWidth || 80;
    
    // For relative scaling
    this.autoScale = options.autoScale !== false;
    this.minValue = options.minValue || 0;
    this.maxValue = options.maxValue || 100;
    
    // Reference to data series and time scale
    this.dataSeries = null;
    this.timeScale = null;
  }
  
  /**
   * Set data series reference
   */
  setDataSeries(dataSeries) {
    this.dataSeries = dataSeries;
  }
  
  /**
   * Set time scale reference
   */
  setTimeScale(timeScale) {
    this.timeScale = timeScale;
  }
  
  /**
   * Render the indicator
   */
  render(ctx, x, y, width, height) {
    // Always clear background first
    ctx.fillStyle = '#000';
    ctx.fillRect(x, y, width, height);
    
    if (!this.dataSeries || !this.timeScale || this.dataSeries.length === 0) {
      // Still render empty Y-axis if enabled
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
    
    // Get visible data
    const visibleBars = this.getVisibleBars();
    if (visibleBars.length === 0) {
      ctx.restore();
      return;
    }
    
    // Auto-scale if needed
    if (this.autoScale) {
      this.calculateScale(visibleBars);
    }
    
    // Render based on type
    switch (this.type) {
      case 'line':
        this.renderLine(ctx, x, y, chartWidth, height, visibleBars);
        break;
      case 'histogram':
        this.renderHistogram(ctx, x, y, chartWidth, height, visibleBars);
        break;
      case 'area':
        this.renderArea(ctx, x, y, chartWidth, height, visibleBars);
        break;
      case 'columns':
        this.renderColumns(ctx, x, y, chartWidth, height, visibleBars);
        break;
    }
    
    ctx.restore();
    
    // Render Y-axis if enabled
    if (this.showYAxis) {
      this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height);
    }
  }
  
  /**
   * Get visible bars from data series
   */
  getVisibleBars() {
    if (!this.timeScale || !this.dataSeries) {
      return [];
    }
    
    // Get visible data from TimeScale
    const visibleData = this.timeScale.getVisibleData();
    if (!visibleData || !visibleData.data || visibleData.data.length === 0) {
      return [];
    }
    
    const result = [];
    const { data, startIndex } = visibleData;
    
    // Process only visible bars
    for (let i = 0; i < data.length; i++) {
      const bar = data[i];
      const value = bar[this.field];
      
      // Skip bars without this indicator value
      if (value === null || value === undefined) continue;
      
      // Calculate X position for visible bar
      const actualIndex = startIndex + i;
      const xPos = this.timeScale.indexToX(actualIndex);
      
      if (xPos !== null && xPos !== undefined) {
        result.push({
          index: actualIndex,
          time: bar.time,
          value: value,
          x: xPos
        });
      }
    }
    
    return result;
  }
  
  /**
   * Calculate auto-scale range
   */
  calculateScale(visibleBars) {
    if (visibleBars.length === 0) return;
    
    let min = Infinity;
    let max = -Infinity;
    
    for (const bar of visibleBars) {
      if (bar.value < min) min = bar.value;
      if (bar.value > max) max = bar.value;
    }
    
    // Add padding
    const range = max - min;
    const padding = range * 0.1;
    
    this.minValue = min - padding;
    this.maxValue = max + padding;
    
    // Handle edge cases
    if (this.minValue === this.maxValue) {
      this.minValue -= 1;
      this.maxValue += 1;
    }
  }
  
  /**
   * Convert value to Y coordinate
   */
  valueToY(value, height) {
    const ratio = (value - this.minValue) / (this.maxValue - this.minValue);
    return height * (1 - ratio);
  }
  
  /**
   * Render as line chart
   */
  renderLine(ctx, x, y, width, height, visibleBars) {
    if (visibleBars.length < 2) return;
    
    ctx.strokeStyle = this.color;
    ctx.lineWidth = this.lineWidth;
    ctx.beginPath();
    
    let firstPoint = true;
    
    for (const bar of visibleBars) {
      const xPos = bar.x;
      const yPos = y + this.valueToY(bar.value, height);
      
      if (firstPoint) {
        ctx.moveTo(xPos, yPos);
        firstPoint = false;
      } else {
        ctx.lineTo(xPos, yPos);
      }
    }
    
    ctx.stroke();
  }
  
  /**
   * Render as histogram
   */
  renderHistogram(ctx, x, y, width, height, visibleBars) {
    const barWidth = this.timeScale.getBarWidth();
    const midY = y + height / 2;
    
    for (const bar of visibleBars) {
      const xPos = bar.x;
      const yPos = y + this.valueToY(bar.value, height);
      
      // Determine color based on value
      if (bar.value >= 50) {
        ctx.fillStyle = '#26a69a'; // Green for above 50
      } else {
        ctx.fillStyle = '#ef5350'; // Red for below 50
      }
      
      // Draw bar from middle to value
      const barHeight = Math.abs(yPos - midY);
      const barY = Math.min(yPos, midY);
      
      ctx.fillRect(xPos - barWidth/2, barY, barWidth * 0.8, barHeight);
    }
  }
  
  /**
   * Render as area chart
   */
  renderArea(ctx, x, y, width, height, visibleBars) {
    if (visibleBars.length < 2) return;
    
    // Draw filled area
    ctx.fillStyle = this.fillColor || this.color + '40'; // Add transparency
    ctx.beginPath();
    
    // Start from bottom
    ctx.moveTo(visibleBars[0].x, y + height);
    
    // Draw top line
    for (const bar of visibleBars) {
      const xPos = bar.x;
      const yPos = y + this.valueToY(bar.value, height);
      ctx.lineTo(xPos, yPos);
    }
    
    // Close path at bottom
    ctx.lineTo(visibleBars[visibleBars.length - 1].x, y + height);
    ctx.closePath();
    ctx.fill();
    
    // Draw line on top
    this.renderLine(ctx, x, y, width, height, visibleBars);
  }
  
  /**
   * Render as columns (for volume, etc.)
   */
  renderColumns(ctx, x, y, width, height, visibleBars) {
    const barWidth = this.timeScale.getBarWidth();
    
    for (const bar of visibleBars) {
      const xPos = bar.x;
      const barHeight = (bar.value / this.maxValue) * height;
      const barY = y + height - barHeight;
      
      // Color based on price direction
      const dataBar = this.dataSeries.getBar(bar.index);
      if (dataBar && dataBar.close >= dataBar.open) {
        ctx.fillStyle = '#26a69a40'; // Green with transparency
      } else {
        ctx.fillStyle = '#ef535040'; // Red with transparency
      }
      
      ctx.fillRect(xPos - barWidth/2, barY, barWidth * 0.8, barHeight);
    }
  }
  
  /**
   * Render Y-axis
   */
  renderYAxis(ctx, x, y, width, height) {
    // Background
    ctx.fillStyle = '#0E1013';
    ctx.fillRect(x, y, width, height);
    
    // Labels
    ctx.fillStyle = '#666';
    ctx.font = '10px monospace';
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    
    const steps = 5;
    for (let i = 0; i <= steps; i++) {
      const value = this.minValue + (this.maxValue - this.minValue) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      
      // Format value based on range
      let text;
      if (this.maxValue - this.minValue < 0.01) {
        text = value.toFixed(6);
      } else if (this.maxValue - this.minValue < 1) {
        text = value.toFixed(4);
      } else if (this.maxValue - this.minValue < 100) {
        text = value.toFixed(2);
      } else {
        text = Math.round(value).toString();
      }
      
      ctx.fillText(text, x + width - 5, yPos);
    }
    
    // Current value box
    const lastBar = this.getVisibleBars().pop();
    if (lastBar) {
      const currentY = y + this.valueToY(lastBar.value, height);
      
      ctx.fillStyle = '#4bffb5';
      ctx.fillRect(x, currentY - 10, width, 20);
      
      ctx.fillStyle = '#000';
      ctx.font = 'bold 11px monospace';
      ctx.textAlign = 'right';
      ctx.textBaseline = 'middle';
      
      const currentText = lastBar.value.toFixed(2);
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
    for (let i = 0; i <= steps; i++) {
      const value = this.minValue + (this.maxValue - this.minValue) * (i / steps);
      const yPos = y + height * (1 - i / steps);
      ctx.fillText(value.toFixed(0), x + width - 5, yPos);
    }
  }
}