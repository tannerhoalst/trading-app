// OverlayCanvas.js
import { Crosshair } from './Crosshair.js';

export class OverlayCanvas {
	/**
	 * @param {HTMLCanvasElement} canvas - The canvas element for the overlay.
	 * @param {ChartRenderer} chartRenderer - Instance of the ChartRenderer to handle pan/zoom.
	 */
	constructor(canvas, chartRenderer) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.chartRenderer = chartRenderer;
		this.dpr = window.devicePixelRatio || 1;

		// Instantiate the crosshair with an adjusted line width.
		this.crosshair = new Crosshair({
			color: 'rgba(255,255,255,0.8)', // Brighter color
			lineWidth: Math.max(1 / this.dpr, 1), // Ensure at least 1px visible
			dashPattern: [2, 2] // Tighter dash pattern for visibility
		});

		// Initialize crosshair state
		this.enabled = true; // Track whether crosshair should be shown
		this.crosshair.setVisible(this.enabled);
		
		// Initial mouse position (center)
		const rect = canvas.getBoundingClientRect();
		this.crosshair.updatePosition(rect.width / 2, rect.height / 2);
		this.handleResize(rect.width, rect.height);

		// State for panning.
		this.isDragging = false;
		this.dragStartX = 0;
		this.dragStartY = 0;
		this.initialPanTimeOffset = 0;
		this.initialPanPriceOffset = 0;

		// Set up direct canvas event listeners
		this._setupEventListeners();
	}
	
	_setupEventListeners() {
		// Store bound methods for proper cleanup
		this._boundMouseMove = this._handleMouseMove.bind(this);
		this._boundMouseDown = this._handleMouseDown.bind(this);
		this._boundMouseUp = this._handleMouseUp.bind(this);
		this._boundMouseLeave = this._handleMouseLeave.bind(this);
		this._boundGlobalMouseUp = this._handleMouseUp.bind(this);
		this._boundWheel = this._handleWheel.bind(this);
		
		// Direct DOM event listeners for better control
		this.canvas.addEventListener('mousemove', this._boundMouseMove);
		this.canvas.addEventListener('mousedown', this._boundMouseDown);
		this.canvas.addEventListener('mouseup', this._boundMouseUp);
		this.canvas.addEventListener('mouseleave', this._boundMouseLeave);
		this.canvas.addEventListener('wheel', this._boundWheel, { passive: false });
		
		// Global mouseup to handle release outside canvas
		window.addEventListener('mouseup', this._boundGlobalMouseUp);
	}
	
	_handleMouseMove(e) {
		const rect = this.canvas.getBoundingClientRect();
		const mouseX = e.clientX - rect.left;
		const mouseY = e.clientY - rect.top;
		
		
		if (this.isDragging) {
			// Horizontal panning via TimeScale
			if (this.chartRenderer && this.chartRenderer.timeScale) {
				const horizontalDelta = e.clientX - this.dragStartX; // Drag right = positive delta
				this.chartRenderer.timeScale.pan(this.lastDragX - horizontalDelta); // Invert for correct direction
				this.lastDragX = horizontalDelta;
			}
			
			// Trigger a re-render
			if (this.chartRenderer) {
				this.chartRenderer.render();
			}
		} else {
			// Normal crosshair update
			this.crosshair.updatePosition(mouseX, mouseY);
		}
		
		// Update crosshair position and render if enabled
		if (this.enabled) {
			this.crosshair.setVisible(true);
			this.renderCrosshair();
		}
	}
	
	_handleMouseDown(e) {
		this.isDragging = true;
		this.dragStartX = e.clientX;
		this.dragStartY = e.clientY;
		this.lastDragX = 0;
		// Change cursor to indicate dragging
		this.canvas.style.cursor = 'grabbing';
	}
	
	_handleMouseUp() {
		if (this.isDragging) {
			this.isDragging = false;
			this.canvas.style.cursor = 'crosshair';
			this.renderCrosshair();
		}
	}
	
	_handleMouseLeave() {
		// Only hide the crosshair if not dragging and crosshair is enabled
		if (!this.isDragging && this.enabled) {
			this.crosshair.setVisible(false);
			this.renderCrosshair();
		}
	}
	
	_handleWheel(e) {
		e.preventDefault(); // Prevent page scroll
		
		if (this.chartRenderer && this.chartRenderer.timeScale) {
			// Calculate zoom factor based on wheel delta
			// Negative delta = zoom in, positive delta = zoom out
			const zoomFactor = e.deltaY > 0 ? 1.1 : 0.9;
			
			// Get mouse position for zoom center
			const rect = this.canvas.getBoundingClientRect();
			const mouseX = e.clientX - rect.left;
			
			// Apply zoom centered at mouse position
			this.chartRenderer.timeScale.zoom(zoomFactor, mouseX);
			
			// Trigger re-render
			this.chartRenderer.render();
		}
	}

	renderCrosshair() {
		// Clear the canvas
		this.ctx.clearRect(0, 0, this.width, this.height);

		// Render the crosshair only if enabled
		if (this.enabled) {
			this.crosshair.setVisible(true);
			this.crosshair.render(this.ctx, this.width, this.height);
		}
	}

	handleResize(width, height) {
		this.width = width;
		this.height = height;
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
		this.renderCrosshair();
	}
	
	/**
	 * Enable or disable the crosshair
	 */
	setEnabled(enabled) {
		if (!this.crosshair) return;
		this.enabled = enabled;
		this.crosshair.setVisible(enabled);
		if (!enabled) {
			// Clear the canvas when disabling
			this.ctx.clearRect(0, 0, this.canvas.width, this.canvas.height);
		} else {
			// Re-render when enabling
			this.renderCrosshair();
		}
	}

	onMouseMove(e) {
		// This is the external API method called by the parent component
		// Forward to our internal handler
		this._handleMouseMove(e);
	}
	
	// Cleanup method to remove all listeners
	cleanup() {
		// Remove canvas listeners
		if (this.canvas) {
			this.canvas.removeEventListener('mousemove', this._boundMouseMove);
			this.canvas.removeEventListener('mousedown', this._boundMouseDown);
			this.canvas.removeEventListener('mouseup', this._boundMouseUp);
			this.canvas.removeEventListener('mouseleave', this._boundMouseLeave);
			this.canvas.removeEventListener('wheel', this._boundWheel);
		}
		
		// Remove global listener
		if (this._boundGlobalMouseUp) {
			window.removeEventListener('mouseup', this._boundGlobalMouseUp);
		}
		
		// Clear references
		this.canvas = null;
		this.ctx = null;
		this.chartRenderer = null;
		this.crosshair = null;
	}
}
