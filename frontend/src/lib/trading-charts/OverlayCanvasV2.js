/**
 * OverlayCanvasV2.js
 * Professional overlay canvas implementation for mouse interactions
 * Handles pan, zoom, and crosshair following TradingView patterns
 */

import { Crosshair } from './crosshair.js';

export class OverlayCanvasV2 {
  constructor(canvas, chartRenderer) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.chartRenderer = chartRenderer;
    this.dpr = window.devicePixelRatio || 1;
    
    // Crosshair
    this.crosshair = new Crosshair({
      color: 'rgba(255,255,255,0.8)',
      lineWidth: Math.max(1 / this.dpr, 1),
      dashPattern: [2, 2]
    });
    
    // Interaction state
    this.isPanning = false;
    this.lastPanX = 0;
    this.crosshairEnabled = true;
    
    // Initial setup
    const rect = canvas.getBoundingClientRect();
    this.handleResize(rect.width, rect.height);
    this.crosshair.setVisible(this.crosshairEnabled);
    this.crosshair.updatePosition(rect.width / 2, rect.height / 2);
    
    // Bind event handlers
    this._bindEventHandlers();
  }
  
  _bindEventHandlers() {
    // Create bound versions for cleanup
    this._onMouseDown = this.onMouseDown.bind(this);
    this._onMouseMove = this.onMouseMove.bind(this);
    this._onMouseUp = this.onMouseUp.bind(this);
    this._onMouseLeave = this.onMouseLeave.bind(this);
    this._onWheel = this.onWheel.bind(this);
    this._onDoubleClick = this.onDoubleClick.bind(this);
    this._onContextMenu = this.onContextMenu.bind(this);
    
    // Mouse events
    this.canvas.addEventListener('mousedown', this._onMouseDown);
    this.canvas.addEventListener('mousemove', this._onMouseMove);
    this.canvas.addEventListener('mouseup', this._onMouseUp);
    this.canvas.addEventListener('mouseleave', this._onMouseLeave);
    this.canvas.addEventListener('dblclick', this._onDoubleClick);
    this.canvas.addEventListener('contextmenu', this._onContextMenu);
    
    // Wheel event with passive: false to allow preventDefault
    this.canvas.addEventListener('wheel', this._onWheel, { passive: false });
    
    // Global mouse up to handle release outside canvas
    this._onGlobalMouseUp = this.onMouseUp.bind(this);
    window.addEventListener('mouseup', this._onGlobalMouseUp);
  }
  
  /**
   * Mouse down - start panning
   */
  onMouseDown(e) {
    if (e.button !== 0) return; // Only left click
    
    this.isPanning = true;
    this.lastPanX = e.clientX;
    this.canvas.style.cursor = 'grabbing';
    
    // Prevent text selection while dragging
    e.preventDefault();
  }
  
  /**
   * Mouse move - handle panning and crosshair
   */
  onMouseMove(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    
    if (this.isPanning && this.chartRenderer?.timeScale) {
      // Calculate delta and pan
      const deltaX = e.clientX - this.lastPanX;
      this.chartRenderer.timeScale.scrollBy(deltaX);  // Positive delta for intuitive dragging
      this.lastPanX = e.clientX;
      
      // Trigger render
      this.chartRenderer.render();
      
      // Hide crosshair while panning
      this.crosshair.setVisible(false);
    } else {
      // Update crosshair
      this.crosshair.updatePosition(x, y);
      if (this.crosshairEnabled && !this.isPanning) {
        this.crosshair.setVisible(true);
      }
    }
    
    this.renderCrosshair();
  }
  
  /**
   * Mouse up - stop panning
   */
  onMouseUp(e) {
    if (this.isPanning) {
      this.isPanning = false;
      this.canvas.style.cursor = 'crosshair';
      
      // Re-enable crosshair
      if (this.crosshairEnabled) {
        const rect = this.canvas.getBoundingClientRect();
        const x = e.clientX - rect.left;
        const y = e.clientY - rect.top;
        this.crosshair.updatePosition(x, y);
        this.crosshair.setVisible(true);
        this.renderCrosshair();
      }
    }
  }
  
  /**
   * Mouse leave - hide crosshair
   */
  onMouseLeave(e) {
    if (!this.isPanning) {
      this.crosshair.setVisible(false);
      this.renderCrosshair();
    }
  }
  
  /**
   * Mouse wheel - zoom
   */
  onWheel(e) {
    e.preventDefault();
    
    if (!this.chartRenderer?.timeScale) return;
    
    // Calculate zoom factor
    // Use smaller steps for smoother zooming
    const wheelDelta = -e.deltaY;
    const scale = wheelDelta > 0 ? 1.05 : 0.95;
    
    // Get mouse position for zoom center
    const rect = this.canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    
    // Apply zoom
    this.chartRenderer.timeScale.zoom(scale, x);
    this.chartRenderer.render();
  }
  
  /**
   * Double click - reset zoom
   */
  onDoubleClick(e) {
    if (!this.chartRenderer?.timeScale) return;
    
    // Reset to fit content or scroll to realtime
    if (e.shiftKey) {
      this.chartRenderer.timeScale.fitContent();
    } else {
      this.chartRenderer.timeScale.scrollToRealtime();
    }
    
    this.chartRenderer.render();
  }
  
  /**
   * Context menu - prevent default
   */
  onContextMenu(e) {
    e.preventDefault();
  }
  
  /**
   * Render crosshair
   */
  renderCrosshair() {
    // Clear canvas
    this.ctx.clearRect(0, 0, this.width, this.height);
    
    // Draw crosshair if visible
    if (this.crosshair && this.crosshair.visible) {
      this.crosshair.render(this.ctx, this.width, this.height);
    }
  }
  
  /**
   * Handle canvas resize
   */
  handleResize(width, height) {
    this.width = width;
    this.height = height;
    
    // Update canvas resolution
    this.canvas.width = width * this.dpr;
    this.canvas.height = height * this.dpr;
    this.ctx.scale(this.dpr, this.dpr);
    
    // Update canvas style
    this.canvas.style.width = width + 'px';
    this.canvas.style.height = height + 'px';
    
    // Redraw
    this.renderCrosshair();
  }
  
  /**
   * Enable/disable crosshair
   */
  setCrosshairEnabled(enabled) {
    this.crosshairEnabled = enabled;
    if (!enabled) {
      this.crosshair.setVisible(false);
      this.renderCrosshair();
    }
  }
  
  /**
   * Cleanup
   */
  destroy() {
    // Remove event listeners
    this.canvas.removeEventListener('mousedown', this._onMouseDown);
    this.canvas.removeEventListener('mousemove', this._onMouseMove);
    this.canvas.removeEventListener('mouseup', this._onMouseUp);
    this.canvas.removeEventListener('mouseleave', this._onMouseLeave);
    this.canvas.removeEventListener('wheel', this._onWheel);
    this.canvas.removeEventListener('dblclick', this._onDoubleClick);
    this.canvas.removeEventListener('contextmenu', this._onContextMenu);
    window.removeEventListener('mouseup', this._onGlobalMouseUp);
    
    // Clear references
    this.canvas = null;
    this.ctx = null;
    this.chartRenderer = null;
    this.crosshair = null;
  }
}
