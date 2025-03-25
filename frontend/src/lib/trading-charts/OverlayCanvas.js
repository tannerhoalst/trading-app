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
			color: '#666666',
			lineWidth: 1 / this.dpr,
			dashPattern: [4, 4]
		});

		// State for panning.
		this.isDragging = false;
		this.dragStartX = 0;
		this.dragStartY = 0;
		this.initialPanTimeOffset = 0;
		this.initialPanPriceOffset = 0;

		// Set up mouse event listeners.
		canvas.addEventListener('mousemove', this.onMouseMove.bind(this));
		canvas.addEventListener('mousedown', this.onMouseDown.bind(this));
		canvas.addEventListener('mouseup', this.onMouseUp.bind(this));
		canvas.addEventListener('mouseleave', this.onMouseLeave.bind(this));

		window.addEventListener('resize', () => this.handleResize());
	}

	resizeCanvas() {
		this.width = this.canvas.clientWidth;
		this.height = this.canvas.clientHeight;
		this.canvas.width = this.width * this.dpr;
		this.canvas.height = this.height * this.dpr;
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
	}

	renderCrosshair() {
		// Clear only the overlay canvas and draw the crosshair.
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.crosshair.render(this.ctx, this.width, this.height);
	}

	handleResize() {
		this.resizeCanvas();
		this.renderCrosshair();
	}

	onMouseMove(e) {
		const rect = this.canvas.getBoundingClientRect();
		const mouseX = e.clientX - rect.left;
		const mouseY = e.clientY - rect.top;

		if (!this.isDragging) {
			this.crosshair.updatePosition(mouseX, mouseY);
			this.crosshair.setVisible(true);
			this.renderCrosshair();
		} else {
			// When dragging, update pan offsets and re-render the chart.
			const deltaX = e.clientX - this.dragStartX;
			const deltaY = e.clientY - this.dragStartY;
			this.chartCanvasInstance.panTimeOffset = this.initialPanTimeOffset + deltaX;
			this.chartCanvasInstance.panPriceOffset = this.initialPanPriceOffset + deltaY;
			this.chartCanvasInstance.render();
			this.renderCrosshair();
		}
	}

	onMouseDown(e) {
		this.isDragging = true;
		this.dragStartX = e.clientX;
		this.dragStartY = e.clientY;
		this.initialPanTimeOffset = this.chartCanvasInstance.panTimeOffset;
		this.initialPanPriceOffset = this.chartCanvasInstance.panPriceOffset;
	}

	onMouseUp(e) {
		this.isDragging = false;
		this.chartCanvasInstance.render();
		this.renderCrosshair();
	}

	onMouseLeave(e) {
		this.crosshair.setVisible(false);
		this.renderCrosshair();
	}
}
