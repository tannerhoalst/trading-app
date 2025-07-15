import { Chart } from './Chart.js';
import { TapeSpeedNew } from './TapeSpeedNew.js';
import { PerpImbalanceNew } from './PerpImbalanceNew.js';
import { PremiumNew } from './PremiumNew.js';
import { PRICE_PANEL_RATIO, INDICATOR_PANEL_RATIO, calculatePanelHeights } from './pixel_mapper.js';

export class ChartCanvas {
	/**
	 * @param {HTMLCanvasElement} canvas
	 * @param {Object} config
	 *   - data: initial candle data
	 *   - candleOptions: for the price chart
	 *   - rightMargin: space for Y-axis labels
	 */
	constructor(canvas, config = {}) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;
		this.rightMargin = config.rightMargin ?? 40;
		
		// Panel ratios
		this.pricePanelRatio = PRICE_PANEL_RATIO;
		this.indicatorPanelRatio = INDICATOR_PANEL_RATIO;
		
		// Calculate panel heights based on container size
		this._updatePanelHeights();

		// pan offsets
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// Set initial canvas dimensions
		this._resizeCanvas();

		// core chart objects
		this.chart = new Chart({
			data: (config.data || []).slice().sort((a, b) => a.time - b.time),
			candleOptions: config.candleOptions,
			rightMargin: this.rightMargin
		});
		
		// Use optimized indicators
		this.tapeSpeed = new TapeSpeedNew({
			valueKey: 'raw',
			lineColor: config.tapeSpeedColor || '#fff',
			lineWidth: config.tapeSpeedWidth || 1
		});
		
		this.perpImbalance = new PerpImbalanceNew({
			imbKey: 'imb',
			oiKey: 'oi',
			lineColor: config.imbalanceLineColor || '#fff',
			lineWidth: config.imbalanceLineWidth || 1
		});
		
		this.premium = new PremiumNew({
			valueKey: 'raw',
			upColor: config.premiumUpColor || '#651319',
			downColor: config.premiumDownColor || '#196513',
			candleWidth: config.premiumWidth || 1
		});

		// Initialize component dimensions
		this.chart.updateDimensions(this.width, this.pricePanelHeight);
		this._updateIndicatorDimensions();
	}

	// allow external code to trigger redraw
	render() {
		this._renderAll();
	}

	handleResize() {
		// Recalculate panel heights based on new canvas size
		this._updatePanelHeights();
		
		this._resizeCanvas();
		this.chart.updateDimensions(this.width, this.pricePanelHeight);
		this._updateIndicatorDimensions();
		this._renderAll();
		
		console.log(`ChartCanvas resized to ${this.width}x${this.height}`);
	}

	_updatePanelHeights() {
		// Get the current height of the canvas element
		const containerHeight = this.canvas.clientHeight || this.canvas.height;
		console.log(`ChartCanvas container height: ${containerHeight}`);
		
		// Calculate panel heights based on container size
		// No need to subtract header height here since the container already accounts for it
		
		// Update panel heights
		this.pricePanelHeight = Math.floor(containerHeight * this.pricePanelRatio);
		this.indicatorPanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		this.imbalancePanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		this.premiumPanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		
		console.log(`Panel heights - Price: ${this.pricePanelHeight}, Indicators: ${this.indicatorPanelHeight}`);
	}

	_resizeCanvas() {
		this.width = this.canvas.clientWidth;
		this.height = this.canvas.clientHeight;
		
		console.log(`DEBUG - ChartCanvas _resizeCanvas - clientWidth/Height: ${this.width}x${this.height}`);
		console.log(`DEBUG - ChartCanvas _resizeCanvas - offsetWidth/Height: ${this.canvas.offsetWidth}x${this.canvas.offsetHeight}`);
		console.log(`DEBUG - ChartCanvas _resizeCanvas - style width/height: ${this.canvas.style.width}x${this.canvas.style.height}`);
		
		// Ensure canvas buffer size matches display size * device pixel ratio
		if (this.canvas.width !== this.width * this.dpr || 
			this.canvas.height !== this.height * this.dpr) {
			this.canvas.width = this.width * this.dpr;
			this.canvas.height = this.height * this.dpr;
			this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
			this.ctx.imageSmoothingEnabled = false;
			
			console.log(`DEBUG - ChartCanvas _resizeCanvas - set canvas dimensions: ${this.canvas.width}x${this.canvas.height}`);
		}
	}

	_updateIndicatorDimensions() {
		// Calculate total chart width (ensuring it's at least 2x visible width for panning)
		const totalWidth = Math.max(
			this.chart.offscreenCanvas.width / this.dpr, 
			this.width * 2
		);
		
		this.tapeSpeed.updateDimensions(totalWidth, this.width, this.indicatorPanelHeight, this.dpr);
		this.perpImbalance.updateDimensions(
			totalWidth,
			this.width,
			this.imbalancePanelHeight,
			this.dpr
		);
		this.premium.updateDimensions(totalWidth, this.width, this.premiumPanelHeight, this.dpr);
	}

	_renderAll() {
		// clear & fill background
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, 0, this.width, this.height);
		
		console.log(`DEBUG - ChartCanvas _renderAll - canvas dimensions: ${this.width}x${this.height}`);
		console.log(`DEBUG - ChartCanvas _renderAll - panel heights - Price: ${this.pricePanelHeight}, Indicators: ${this.indicatorPanelHeight}`);
		
		// Draw a red border around the entire canvas for debugging
		this.ctx.strokeStyle = '#FF0000';
		this.ctx.lineWidth = 2;
		this.ctx.strokeRect(0, 0, this.width, this.height);

		// render price panel
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, 0, this.width, this.pricePanelHeight);
		this.ctx.clip();
		this.chart.panTimeOffset = this.panTimeOffset;
		this.chart.panPriceOffset = this.panPriceOffset;
		this.chart.render(this.ctx, 0, 0, this.width, this.pricePanelHeight);
		this.ctx.restore();

		// draw separators
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		const y1 = this.pricePanelHeight;
		const y2 = y1 + this.indicatorPanelHeight;
		const y3 = y2 + this.imbalancePanelHeight;
		[y1, y2, y3].forEach((y) => {
			this.ctx.beginPath();
			this.ctx.moveTo(0, y);
			this.ctx.lineTo(this.width, y);
			this.ctx.stroke();
		});
		
		console.log(`DEBUG - ChartCanvas _renderAll - separator positions: ${y1}, ${y2}, ${y3}`);
		
		// Draw borders around each panel for debugging
		this.ctx.strokeStyle = '#00FF00';
		this.ctx.lineWidth = 2;
		this.ctx.strokeRect(0, 0, this.width, y1); // Price panel
		this.ctx.strokeRect(0, y1, this.width, this.indicatorPanelHeight); // Tape speed panel
		this.ctx.strokeRect(0, y2, this.width, this.imbalancePanelHeight); // Perp imbalance panel
		this.ctx.strokeRect(0, y3, this.width, this.premiumPanelHeight); // Premium panel

		// render tape speed panel
		this.tapeSpeed.render(
			this.ctx,
			0,
			y1,
			this.width,
			this.indicatorPanelHeight,
			this.panTimeOffset,
			this.dpr
		);

		// render perp imbalance panel
		this.perpImbalance.render(
			this.ctx,
			0,
			y2,
			this.width,
			this.imbalancePanelHeight,
			this.panTimeOffset,
			this.dpr
		);

		// render premium panel
		this.premium.render(
			this.ctx,
			0,
			y3,
			this.width,
			this.premiumPanelHeight,
			this.panTimeOffset,
			this.dpr
		);
	}

	// bulk updates
	setData(data) {
		this.chart.updateData(data.slice().sort((a, b) => a.time - b.time));
		this._renderAll(); // Ensure a redraw after bulk data update
	}
	setTapeSpeedData(ts) {
		this.tapeSpeed.updateData(ts);
		this._renderAll(); // Ensure a redraw
	}
	setPerpImbalanceData(pi) {
		this.perpImbalance.updateData(pi);
		this._renderAll(); // Ensure a redraw
	}
	setPremiumData(p) {
		this.premium.updateData(p);
		this._renderAll(); // Ensure a redraw
	}

	// incremental APIs
	newCandle(c) {
		this.chart.newCandle(c);
	}
	updateCandle(c) {
		this.chart.updateCandle(c);
	}
	newBands(p) {
		this.chart.newBands(p);
	}
	newTapeSpeed(p) {
		this.tapeSpeed.addNewPoint(p);
	}
	updateTapeSpeed(p) {
		this.tapeSpeed.updatePoint(p);
	}
	newPerpImbalance(p) {
		this.perpImbalance.addNewPoint(p);
	}
	updatePerpImbalance(p) {
		this.perpImbalance.updatePoint(p);
	}
	newPremium(p) {
		this.premium.addNewPoint(p);
	}
	updatePremium(p) {
		this.premium.updatePoint(p);
	}
}
