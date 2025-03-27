import { Chart } from './Chart.js';
import { VolumeChart } from './volume.js';
import { TapeSpeed } from './tapeSpeed.js';
import { PerpImbalance } from './PerpImbalance.js';
import { Premium } from './Premium.js';

export class ChartCanvas {
	/**
	 * @param {HTMLCanvasElement} canvas - The canvas element for static rendering.
	 * @param {Object} config - Configuration options.
	 *   Expected properties:
	 *     - data: initial candle data
	 *     - candleOptions: options for the candle chart
	 *     - rightMargin: right margin for the price axis
	 *     - tapeSpeed: (boolean) if true, render the tape speed indicator; otherwise render volume.
	 */
	constructor(canvas, config = {}) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;
		this.rightMargin = config.rightMargin || 40;
		this.resizeCanvas();

		// Data arrays.
		this.data = (config.data || []).sort((a, b) => a.time - b.time);
		this.volumeData = [];
		this.tapeSpeedData = [];
		this.perpImbalanceData = [];
		this.premiumData = [];

		// Flag to decide which indicator to render.
		this.tapeSpeedEnabled = config.tapeSpeed === true;

		// Instantiate the main Chart (price chart) instance.
		this.chart = new Chart({
			data: this.data,
			candleOptions: config.candleOptions,
			rightMargin: this.rightMargin
		});

		// Instantiate additional renderers.
		this.volumeChart = new VolumeChart({
			barWidth: 1 / this.dpr,
			gap: config.candleOptions.gap || 0,
			upColor: config.candleOptions.upColor || '#4bffb5',
			downColor: config.candleOptions.downColor || '#ff4976'
		});
		this.tapeSpeed = new TapeSpeed({
			lineColor: '#fff',
			lineWidth: 1,
			dashPattern: []
		});
		this.perpImbalance = new PerpImbalance({
			barWidth: 1 / this.dpr,
			gap: config.candleOptions.gap || 0
		});
		// Pass barWidth and gap to Premium so it matches the Chart.
		this.premium = new Premium({
			barWidth: 1 / this.dpr,
			gap: config.candleOptions.gap || 0
		});

		// Pan offsets (updated by panning from overlay events).
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// Compute indicator dimensions initially.
		if (this.data.length) {
			this.updateAxes();
			this.updateIndicatorDimensions();
			this.render();
		}

		window.addEventListener('resize', () => this.handleResize());
	}

	// Resize the main canvas and update price panel dimensions.
	resizeCanvas() {
		this.width = this.canvas.clientWidth;
		this.height = this.canvas.clientHeight;
		this.canvas.width = this.width * this.dpr;
		this.canvas.height = this.height * this.dpr;
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
		if (this.chart) {
			// Price panel now takes 62.5% of the canvas height.
			this.chart.updateDimensions(this.width, this.height * 0.625);
		}
	}

	updateAxes() {
		this.resizeCanvas();
	}

	/**
	 * Calculate and update the dimensions for the tape speed, perp imbalance,
	 * and premium indicators. Call this when the canvas or data dimensions change.
	 */
	updateIndicatorDimensions() {
		// Compute totalChartWidth from the main chart's offscreen canvas.
		const totalChartWidth = this.chart.offscreenCanvas.width / this.dpr;
		// Define panel heights:
		this.pricePanelHeight = this.height * 0.625; // 62.5% for price chart
		this.indicatorPanelHeight = this.height * 0.125; // 12.5% for tape speed (or volume)
		this.imbalancePanelHeight = this.height * 0.125; // 12.5% for perp imbalance
		this.premiumPanelHeight = this.height * 0.125; // 12.5% for premium index

		if (this.tapeSpeedEnabled) {
			this.tapeSpeed.updateDimensions(
				totalChartWidth,
				this.width,
				this.indicatorPanelHeight,
				this.dpr
			);
		}
		this.perpImbalance.updateDimensions(this.width, this.imbalancePanelHeight);
		this.premium.updateDimensions(totalChartWidth, this.width, this.premiumPanelHeight, this.dpr);
	}

	render() {
		// Clear canvas and fill background.
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, 0, this.width, this.height);

		// Render the price chart.
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, 0, this.width, this.pricePanelHeight);
		this.ctx.clip();
		this.chart.panTimeOffset = this.panTimeOffset;
		this.chart.panPriceOffset = this.panPriceOffset;
		this.chart.render(this.ctx, 0, 0, this.width, this.pricePanelHeight);
		this.ctx.restore();

		// Separator between price and indicator panels.
		this.ctx.beginPath();
		this.ctx.moveTo(0, this.pricePanelHeight);
		this.ctx.lineTo(this.width, this.pricePanelHeight);
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		this.ctx.stroke();

		// Render indicator panel (tape speed or volume).
		if (this.tapeSpeedEnabled) {
			this.tapeSpeed.render(
				this.ctx,
				0,
				this.pricePanelHeight,
				this.width,
				this.indicatorPanelHeight,
				this.panTimeOffset,
				this.dpr
			);
		} else {
			this.volumeChart.render(
				this.ctx,
				this.volumeData,
				0,
				this.pricePanelHeight,
				this.width,
				this.indicatorPanelHeight,
				this.panTimeOffset,
				this.dpr
			);
		}

		// Separator between indicator and imbalance panels.
		this.ctx.beginPath();
		this.ctx.moveTo(0, this.pricePanelHeight + this.indicatorPanelHeight);
		this.ctx.lineTo(this.width, this.pricePanelHeight + this.indicatorPanelHeight);
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		this.ctx.stroke();

		// Render perp imbalance panel.
		this.perpImbalance.render(
			this.ctx,
			0,
			this.pricePanelHeight + this.indicatorPanelHeight,
			this.width,
			this.imbalancePanelHeight,
			this.panTimeOffset
		);

		// Separator between imbalance and premium panels.
		this.ctx.beginPath();
		this.ctx.moveTo(
			0,
			this.pricePanelHeight + this.indicatorPanelHeight + this.imbalancePanelHeight
		);
		this.ctx.lineTo(
			this.width,
			this.pricePanelHeight + this.indicatorPanelHeight + this.imbalancePanelHeight
		);
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		this.ctx.stroke();

		// Render premium panel.
		this.premium.render(
			this.ctx,
			0,
			this.pricePanelHeight + this.indicatorPanelHeight + this.imbalancePanelHeight,
			this.width,
			this.premiumPanelHeight,
			this.panTimeOffset,
			this.dpr
		);

		// Draw axes for the price panel.
		if (this.chart.scalingEngine) {
			this.drawAxes();
		}
	}

	drawAxes() {
		const tickCountPrice = 5;
		const priceRange = this.chart.scalingEngine.maxPrice - this.chart.scalingEngine.minPrice;
		const priceInterval = priceRange / tickCountPrice;
		this.ctx.textAlign = 'left';
		this.ctx.fillStyle = '#888';
		for (let i = 0; i <= tickCountPrice; i++) {
			const price = this.chart.scalingEngine.minPrice + i * priceInterval;
			const yPos = this.chart.scalingEngine.priceToY(price) + this.panPriceOffset;
			const label = price.toFixed(2);
			this.ctx.fillText(label, this.width - this.rightMargin + 5, yPos);
		}
	}

	handleResize() {
		this.resizeCanvas();
		this.updateIndicatorDimensions();
		this.render();
	}

	// Data update methods.
	setData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		this.chart.updateData(this.data);
		this.updateAxes();
		this.updateIndicatorDimensions();
		this.render();
	}

	setVolumeData(volumeData) {
		this.volumeData = volumeData.sort((a, b) => a.time - b.time);
		this.render();
	}

	setTapeSpeedData(tapeSpeedData) {
		console.log('setting tape speed data');
		this.tapeSpeedData = tapeSpeedData.sort((a, b) => a.time - b.time);
		this.tapeSpeed.updateData(this.tapeSpeedData);
		this.render();
	}

	/**
	 * Set the data for the Perp Imbalance rendering.
	 * Each data point should contain time, open, and close values.
	 * @param {Array} perpImbalanceData
	 */
	setPerpImbalanceData(perpImbalanceData) {
		this.perpImbalanceData = perpImbalanceData.sort((a, b) => a.time - b.time);
		this.perpImbalance.updateData(this.perpImbalanceData);
		this.perpImbalance.updateDimensions(this.width, this.imbalancePanelHeight);
		this.render();
	}

	/**
	 * Set the data for the Premium rendering.
	 * Each data point should contain time and close prices for both perp and spot.
	 * @param {Array} premiumData
	 */
	setPremiumData(premiumData) {
		this.premiumData = premiumData.sort((a, b) => a.time - b.time);
		this.premium.updateData(this.premiumData);
		this.render();
	}
}
