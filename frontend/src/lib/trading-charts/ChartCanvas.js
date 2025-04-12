import { Chart } from './Chart.js';
import { TapeSpeed } from './TapeSpeed.js';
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

		this.chart = new Chart({
			data: this.data,
			candleOptions: config.candleOptions,
			rightMargin: this.rightMargin
		});
		this.tapeSpeed = new TapeSpeed({
			lineColor: '#fff',
			lineWidth: 1
		});
		this.perpImbalance = new PerpImbalance({
			barWidth: 1 / this.dpr,
			gap: 0
		});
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

		this.tapeSpeed.updateDimensions(
			totalChartWidth,
			this.width,
			this.indicatorPanelHeight,
			this.dpr
		);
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
		this.tapeSpeed.render(
			this.ctx,
			0,
			this.pricePanelHeight,
			this.width,
			this.indicatorPanelHeight,
			this.panTimeOffset,
			this.dpr
		);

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

	// ======================================================
	// New methods for incremental updates.

	/**
	 * Add a new candle.
	 * This should be called when a new candle_open_time is detected.
	 * @param {Object} candle - The new candle object.
	 */
	newCandle(candle) {
		this.data.push(candle);
		if (typeof this.chart.newCandle === 'function') {
			this.chart.newCandle(candle);
		} else {
			this.chart.updateData(this.data);
		}
		// You can also add similar calls for volume if needed.
		this.render();
	}

	/**
	 * Update the current (most recent) candle.
	 * This should be called for live updates when the candle_open_time remains the same.
	 * @param {Object} updatedCandle - The updated candle object.
	 */
	updateCandle(updatedCandle) {
		if (this.data.length > 0) {
			this.data[this.data.length - 1] = updatedCandle;
			if (typeof this.chart.updateCandle === 'function') {
				this.chart.updateCandle(updatedCandle);
			} else {
				this.chart.updateData(this.data);
			}
			this.render();
		}
	}

	// ------------------------------------------------------
	// New methods for incremental tape speed updates.
	newTapeSpeed(newPoint) {
		// Add a new tape speed data point.
		this.tapeSpeedData.push(newPoint);
		if (typeof this.tapeSpeed.newTapeSpeed === 'function') {
			this.tapeSpeed.newTapeSpeed(newPoint);
		} else {
			this.tapeSpeed.updateData(this.tapeSpeedData);
		}
		this.render();
	}

	updateTapeSpeed(updatedPoint) {
		if (this.tapeSpeedData.length > 0) {
			this.tapeSpeedData[this.tapeSpeedData.length - 1] = updatedPoint;
			if (typeof this.tapeSpeed.updateTapeSpeed === 'function') {
				this.tapeSpeed.updateTapeSpeed(updatedPoint);
			} else {
				this.tapeSpeed.updateData(this.tapeSpeedData);
			}
			this.render();
		}
	}

	// ------------------------------------------------------
	// New methods for incremental perp imbalance updates.
	newPerpImbalance(newPoint) {
		this.perpImbalanceData.push(newPoint);
		if (typeof this.perpImbalance.newPerpImbalance === 'function') {
			this.perpImbalance.newPerpImbalance(newPoint);
		} else {
			this.perpImbalance.updateData(this.perpImbalanceData);
		}
		this.render();
	}

	updatePerpImbalance(updatedPoint) {
		if (this.perpImbalanceData.length > 0) {
			this.perpImbalanceData[this.perpImbalanceData.length - 1] = updatedPoint;
			if (typeof this.perpImbalance.updatePerpImbalance === 'function') {
				this.perpImbalance.updatePerpImbalance(updatedPoint);
			} else {
				this.perpImbalance.updateData(this.perpImbalanceData);
			}
			this.render();
		}
	}

	// ------------------------------------------------------
	// New methods for incremental premium updates.
	newPremium(newPoint) {
		this.premiumData.push(newPoint);
		if (typeof this.premium.newPremium === 'function') {
			this.premium.newPremium(newPoint);
		} else {
			this.premium.updateData(this.premiumData);
		}
		this.render();
	}

	updatePremium(updatedPoint) {
		if (this.premiumData.length > 0) {
			this.premiumData[this.premiumData.length - 1] = updatedPoint;
			if (typeof this.premium.updatePremium === 'function') {
				this.premium.updatePremium(updatedPoint);
			} else {
				this.premium.updateData(this.premiumData);
			}
			this.render();
		}
	}
}
