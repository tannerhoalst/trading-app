// OverlayCanvas.js
import { Crosshair } from './Crosshair.js';

export class OverlayCanvas {
	/**
	 * @param {HTMLCanvasElement} canvas - The canvas element for the overlay.
	 * @param {ChartCanvas} chartCanvasInstance - Instance of the ChartCanvas to trigger full re-renders on pan.
	 */
	constructor(canvas, chartCanvasInstance) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.chartCanvasInstance = chartCanvasInstance;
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
		
		// Direct DOM event listeners for better control
		this.canvas.addEventListener('mousemove', this._boundMouseMove);
		this.canvas.addEventListener('mousedown', this._boundMouseDown);
		this.canvas.addEventListener('mouseup', this._boundMouseUp);
		this.canvas.addEventListener('mouseleave', this._boundMouseLeave);
		
		// Global mouseup to handle release outside canvas
		window.addEventListener('mouseup', this._boundGlobalMouseUp);
	}
	
	_handleMouseMove(e) {
		const rect = this.canvas.getBoundingClientRect();
		const mouseX = e.clientX - rect.left;
		const mouseY = e.clientY - rect.top;
		
		
		if (this.isDragging) {
			// Drag/pan logic - reversed horizontal direction for more intuitive dragging
			const deltaX = e.clientX - this.dragStartX;
			const deltaY = e.clientY - this.dragStartY;
			this.chartCanvasInstance.panTimeOffset = this.initialPanTimeOffset - deltaX; // Reversed: drag left to see earlier data
			this.chartCanvasInstance.panPriceOffset = this.initialPanPriceOffset + deltaY;
			this.chartCanvasInstance.render();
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
		this.initialPanTimeOffset = this.chartCanvasInstance.panTimeOffset;
		this.initialPanPriceOffset = this.chartCanvasInstance.panPriceOffset;
	}
	
	_handleMouseUp() {
		if (this.isDragging) {
			this.isDragging = false;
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
		}
		
		// Remove global listener
		if (this._boundGlobalMouseUp) {
			window.removeEventListener('mouseup', this._boundGlobalMouseUp);
		}
		
		// Clear references
		this.canvas = null;
		this.ctx = null;
		this.chartCanvasInstance = null;
		this.crosshair = null;
	}
}
