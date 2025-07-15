// OverlayCanvas.js
import { Crosshair } from './crosshair.js';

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
		this.resizeCanvas();

		// Instantiate the crosshair with an adjusted line width.
		this.crosshair = new Crosshair({
			color: 'rgba(255,255,255,0.8)', // Brighter color
			lineWidth: Math.max(1 / this.dpr, 1), // Ensure at least 1px visible
			dashPattern: [2, 2] // Tighter dash pattern for visibility
		});

		// Initialize crosshair as visible (was defaulting to hidden)
		this.crosshair.setVisible(true);
		
		// Initial mouse position (center)
		const rect = canvas.getBoundingClientRect();
		this.crosshair.updatePosition(rect.width / 2, rect.height / 2);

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
		// Direct DOM event listeners for better control
		this.canvas.addEventListener('mousemove', this._handleMouseMove.bind(this));
		this.canvas.addEventListener('mousedown', this._handleMouseDown.bind(this));
		this.canvas.addEventListener('mouseup', this._handleMouseUp.bind(this));
		this.canvas.addEventListener('mouseleave', this._handleMouseLeave.bind(this));
		
		// Global mouseup to handle release outside canvas
		window.addEventListener('mouseup', this._handleGlobalMouseUp = this._handleMouseUp.bind(this));
	}
	
	_handleMouseMove(e) {
		const rect = this.canvas.getBoundingClientRect();
		const mouseX = e.clientX - rect.left;
		const mouseY = e.clientY - rect.top;
		
		console.log(`DEBUG - OverlayCanvas _handleMouseMove - mouse position: ${mouseX}, ${mouseY}`);
		console.log(`DEBUG - OverlayCanvas _handleMouseMove - canvas rect: ${rect.left}, ${rect.top}, ${rect.width}, ${rect.height}`);
		console.log(`DEBUG - OverlayCanvas _handleMouseMove - client position: ${e.clientX}, ${e.clientY}`);
		
		if (this.isDragging) {
			// Drag/pan logic
			const deltaX = e.clientX - this.dragStartX;
			const deltaY = e.clientY - this.dragStartY;
			this.chartCanvasInstance.panTimeOffset = this.initialPanTimeOffset + deltaX;
			this.chartCanvasInstance.panPriceOffset = this.initialPanPriceOffset + deltaY;
			this.chartCanvasInstance.render();
		} else {
			// Normal crosshair update
			this.crosshair.updatePosition(mouseX, mouseY);
		}
		
		// Always ensure crosshair is visible and render
		this.crosshair.setVisible(true);
		this.renderCrosshair();
	}
	
	_handleMouseDown(e) {
		this.isDragging = true;
		this.dragStartX = e.clientX;
		this.dragStartY = e.clientY;
		this.initialPanTimeOffset = this.chartCanvasInstance.panTimeOffset;
		this.initialPanPriceOffset = this.chartCanvasInstance.panPriceOffset;
	}
	
	_handleMouseUp(e) {
		if (this.isDragging) {
			this.isDragging = false;
			this.renderCrosshair();
		}
	}
	
	_handleMouseLeave(e) {
		// Only hide the crosshair if not dragging
		if (!this.isDragging) {
			this.crosshair.setVisible(false);
			this.renderCrosshair();
		}
	}

	resizeCanvas() {
		// Get actual dimensions from the canvas element's style or client properties
		this.width = this.canvas.clientWidth || this.canvas.offsetWidth;
		this.height = this.canvas.clientHeight || this.canvas.offsetHeight;
		
		console.log(`DEBUG - OverlayCanvas resizeCanvas - clientWidth/Height: ${this.canvas.clientWidth}x${this.canvas.clientHeight}`);
		console.log(`DEBUG - OverlayCanvas resizeCanvas - offsetWidth/Height: ${this.canvas.offsetWidth}x${this.canvas.offsetHeight}`);
		console.log(`DEBUG - OverlayCanvas resizeCanvas - style width/height: ${this.canvas.style.width}x${this.canvas.style.height}`);
		
		// Set canvas dimensions to match physical pixels for proper rendering
		if (this.canvas.width !== this.width * this.dpr || 
			this.canvas.height !== this.height * this.dpr) {
			this.canvas.width = this.width * this.dpr;
			this.canvas.height = this.height * this.dpr;
			this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
			this.ctx.imageSmoothingEnabled = false;
			
			console.log(`DEBUG - OverlayCanvas resizeCanvas - set canvas dimensions: ${this.canvas.width}x${this.canvas.height}`);
		}
	}

	renderCrosshair() {
		// Always check if resize needed before rendering
		this.resizeCanvas();
		
		// Clear the canvas
		this.ctx.clearRect(0, 0, this.width, this.height);
		
		// Make sure we can see the crosshair
		this.crosshair.setVisible(true);
		
		// Render the crosshair
		this.crosshair.render(this.ctx, this.width, this.height);
	}

	handleResize() {
		this.resizeCanvas();
		this.renderCrosshair();
	}

	onMouseMove(e) {
		// This is the external API method called by the parent component
		// Forward to our internal handler
		this._handleMouseMove(e);
	}
	
	// Cleanup method to remove global listeners
	cleanup() {
		if (this._handleGlobalMouseUp) {
			window.removeEventListener('mouseup', this._handleGlobalMouseUp);
		}
	}
}
