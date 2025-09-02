/**
 * Base class for indicator rendering
 * Provides common functionality for all indicators
 */

export class IndicatorRenderer {
  constructor(options = {}) {
    this.name = options.name || 'Indicator';
    this.height = options.height || 100;
    this.padding = options.padding || { top: 10, bottom: 10, left: 0, right: 50 };
    this.colors = options.colors || {};
    this.dataSeries = null;
    this.canvas = null;
    this.ctx = null;
    this.width = 0;
    this.visible = true;
    this.timeScale = null;
    this.minValue = 0;
    this.maxValue = 0;
    this.autoScale = options.autoScale !== false;
    this.formatValue = options.formatValue || ((v) => v.toFixed(2));
    this.currentValueBox = options.currentValueBox !== false;
  }

  setCanvas(canvas) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.width = canvas.width;
  }

  setDataSeries(dataSeries) {
    this.dataSeries = dataSeries;
  }

  setTimeScale(timeScale) {
    this.timeScale = timeScale;
  }

  setVisible(visible) {
    this.visible = visible;
  }

  updateRange(min, max) {
    this.minValue = min;
    this.maxValue = max;
  }

  valueToY(value) {
    const range = this.maxValue - this.minValue;
    if (range === 0) return this.height / 2;
    
    const ratio = (value - this.minValue) / range;
    return this.padding.top + (1 - ratio) * (this.height - this.padding.top - this.padding.bottom);
  }

  clear() {
    if (this.ctx) {
      this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
    }
  }

  // Override in subclasses
  calculateRange(visibleData) {
    // Default implementation
    return { min: 0, max: 100 };
  }

  // Override in subclasses
  render(visibleData) {
    // Default implementation
  }

  // Override in subclasses  
  renderCurrentValue(value) {
    // Default implementation
  }
}