// ChartCanvas.js

import { Chart } from './Chart.js';
import { VolumeChart } from './volume.js';
import { TapeSpeed } from './tapeSpeed.js';
import PerpImbalance from './PerpImbalance.js';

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

		// Flag to decide which indicator to render.
		this.tapeSpeedEnabled = config.tapeSpeed === true;

		// Instantiate the Chart (price chart) instance.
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
		// Instantiate PerpImbalance with similar options.
		this.perpImbalance = new PerpImbalance({
			barWidth: 1 / this.dpr,
			gap: config.candleOptions.gap || 0
		});

		// Pan offsets (updated by panning from overlay events).
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		if (this.data.length) {
			this.updateAxes();
			this.render();
		}

		window.addEventListener('resize', () => this.handleResize());
	}

	resizeCanvas() {
		this.width = this.canvas.clientWidth;
		this.height = this.canvas.clientHeight;
		this.canvas.width = this.width * this.dpr;
		this.canvas.height = this.height * this.dpr;
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
		if (this.chart) {
			// Assume price panel takes 60% of the canvas height.
			this.chart.updateDimensions(this.width, this.height * 0.6);
		}
	}

	updateAxes() {
		this.resizeCanvas();
	}

	render() {
		// Clear canvas and fill background.
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, 0, this.width, this.height);

		// Define panel heights.
		const pricePanelHeight = this.height * 0.6;
		const indicatorPanelHeight = this.height * 0.2; // used for volume OR tape speed
		const imbalancePanelHeight = this.height - pricePanelHeight - indicatorPanelHeight;

		// Render the price chart.
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, 0, this.width, pricePanelHeight);
		this.ctx.clip();
		this.chart.panTimeOffset = this.panTimeOffset;
		this.chart.panPriceOffset = this.panPriceOffset;
		this.chart.render(this.ctx, 0, 0, this.width, pricePanelHeight);
		this.ctx.restore();

		// Separator between price and indicator panels.
		this.ctx.beginPath();
		this.ctx.moveTo(0, pricePanelHeight);
		this.ctx.lineTo(this.width, pricePanelHeight);
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		this.ctx.stroke();

		// Render indicator panel.
		if (this.tapeSpeedEnabled) {
			// For panning, simply render using the existing offscreen canvas.
			this.tapeSpeed.render(
				this.ctx,
				0,
				pricePanelHeight,
				this.width,
				indicatorPanelHeight,
				this.panTimeOffset,
				this.dpr
			);
		} else {
			// Render volume indicator.
			this.volumeChart.render(
				this.ctx,
				this.volumeData,
				0,
				pricePanelHeight,
				this.width,
				indicatorPanelHeight,
				this.panTimeOffset,
				this.dpr
			);
		}

		// Separator between indicator and imbalance panels.
		this.ctx.beginPath();
		this.ctx.moveTo(0, pricePanelHeight + indicatorPanelHeight);
		this.ctx.lineTo(this.width, pricePanelHeight + indicatorPanelHeight);
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		this.ctx.stroke();

		// Update PerpImbalance dimensions for its panel.
		this.perpImbalance.updateDimensions(this.width, imbalancePanelHeight);
		this.perpImbalance.render(
			this.ctx,
			0,
			pricePanelHeight + indicatorPanelHeight,
			this.width,
			imbalancePanelHeight,
			this.panTimeOffset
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
		// Update tape speed dimensions on resize.
		if (this.tapeSpeedEnabled) {
			const totalChartWidth = this.chart.offscreenCanvas.width / this.dpr;
			const indicatorPanelHeight = this.height * 0.2;
			this.tapeSpeed.updateDimensions(totalChartWidth, this.width, indicatorPanelHeight, this.dpr);
		}
		this.render();
	}

	// Data update methods.
	setData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		this.chart.updateData(this.data);
		this.updateAxes();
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
		// Update dimensions since new data may change the full time range.
		const totalChartWidth = this.chart.offscreenCanvas.width / this.dpr;
		const indicatorPanelHeight = this.height * 0.2;
		this.tapeSpeed.updateDimensions(totalChartWidth, this.width, indicatorPanelHeight, this.dpr);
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
		this.render();
	}
}
