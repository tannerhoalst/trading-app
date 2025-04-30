// src/lib/trading-charts/ChartCanvas.js

import { Chart } from './Chart.js';
import { TapeSpeed } from './TapeSpeed.js';
import { PerpImbalance } from './PerpImbalance.js';
import { Premium } from './Premium.js';
import { PRICE_PANEL_HEIGHT, INDICATOR_PANEL_HEIGHT } from './pixel_mapper.js';

export class ChartCanvas {
	/**
	 * @param {HTMLCanvasElement} canvas
	 * @param {Object} config
	 *   - data: initial candle data
	 *   - candleOptions: for the price chart
	 *   - rightMargin: space for Y‑axis labels
	 */
	constructor(canvas, config = {}) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;
		this.rightMargin = config.rightMargin ?? 40;

		// fixed panel heights (px) to match your backend
		this.pricePanelHeight = PRICE_PANEL_HEIGHT;
		this.indicatorPanelHeight = INDICATOR_PANEL_HEIGHT;
		this.imbalancePanelHeight = INDICATOR_PANEL_HEIGHT;
		this.premiumPanelHeight = INDICATOR_PANEL_HEIGHT;

		// raw data series
		this.data = (config.data || []).slice().sort((a, b) => a.time - b.time);
		this.volumeData = [];
		this.tapeSpeedData = [];
		this.perpImbalanceData = [];
		this.premiumData = [];

		// core chart objects
		this.chart = new Chart({
			data: this.data,
			candleOptions: config.candleOptions,
			rightMargin: this.rightMargin
		});
		this.tapeSpeed = new TapeSpeed();
		this.perpImbalance = new PerpImbalance();
		this.premium = new Premium();

		// pan offsets
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// initial sizing & render
		this.resizeCanvas();
		this.updateIndicatorDimensions();
		this.render();

		window.addEventListener('resize', () => this.handleResize());
	}

	// ——————————————————————————————————————————————————————————————————————————————
	// Canvas sizing: fixed total height = price + 3×indicator
	resizeCanvas() {
		this.width = this.canvas.clientWidth;
		this.height =
			this.pricePanelHeight +
			this.indicatorPanelHeight +
			this.imbalancePanelHeight +
			this.premiumPanelHeight;

		this.canvas.width = this.width * this.dpr;
		this.canvas.height = this.height * this.dpr;
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;

		// resize price chart
		this.chart.updateDimensions(this.width, this.pricePanelHeight);
	}

	handleResize() {
		this.resizeCanvas();
		this.updateIndicatorDimensions();
		this.render();
	}

	// ——————————————————————————————————————————————————————————————————————————————
	// Indicator sizing
	updateIndicatorDimensions() {
		const totalChartWidth = this.chart.offscreenCanvas.width / this.dpr;

		this.tapeSpeed.updateDimensions(
			totalChartWidth,
			this.width,
			this.indicatorPanelHeight,
			this.dpr
		);
		this.perpImbalance.updateDimensions(
			totalChartWidth,
			this.width,
			this.imbalancePanelHeight,
			this.dpr
		);
		this.premium.updateDimensions(totalChartWidth, this.width, this.premiumPanelHeight, this.dpr);
	}

	// ——————————————————————————————————————————————————————————————————————————————
	// Full repaint
	render() {
		// clear & background
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, 0, this.width, this.height);

		// price panel
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, 0, this.width, this.pricePanelHeight);
		this.ctx.clip();
		this.chart.panTimeOffset = this.panTimeOffset;
		this.chart.panPriceOffset = this.panPriceOffset;
		this.chart.render(this.ctx, 0, 0, this.width, this.pricePanelHeight);
		this.ctx.restore();

		// separator
		this.ctx.strokeStyle = '#666';
		this.ctx.lineWidth = 1;
		const y1 = this.pricePanelHeight;
		this.ctx.beginPath();
		this.ctx.moveTo(0, y1);
		this.ctx.lineTo(this.width, y1);
		this.ctx.stroke();

		// tape/volume panel
		this.tapeSpeed.render(
			this.ctx,
			0,
			this.pricePanelHeight,
			this.width,
			this.indicatorPanelHeight,
			this.panTimeOffset,
			this.dpr
		);

		// separator
		const y2 = y1 + this.indicatorPanelHeight;
		this.ctx.beginPath();
		this.ctx.moveTo(0, y2);
		this.ctx.lineTo(this.width, y2);
		this.ctx.stroke();

		// perp imbalance panel
		this.perpImbalance.render(
			this.ctx,
			0,
			y2,
			this.width,
			this.imbalancePanelHeight,
			this.panTimeOffset,
			this.dpr
		);

		// separator
		const y3 = y2 + this.imbalancePanelHeight;
		this.ctx.beginPath();
		this.ctx.moveTo(0, y3);
		this.ctx.lineTo(this.width, y3);
		this.ctx.stroke();

		// premium panel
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

	// ——————————————————————————————————————————————————————————————————————————————
	// Bulk‑set methods (for your Svelte code’s setXxxData calls)
	setData(data) {
		this.data = data.slice().sort((a, b) => a.time - b.time);
		this.chart.updateData(this.data);
		this.render();
	}
	setVolumeData(vol) {
		this.volumeData = vol;
		this.chart.updateVolume(this.volumeData);
		this.render();
	}
	setTapeSpeedData(ts) {
		this.tapeSpeedData = ts;
		this.tapeSpeed.updateData(this.tapeSpeedData);
		this.render();
	}
	setPerpImbalanceData(pi) {
		this.perpImbalanceData = pi;
		this.perpImbalance.updateData(this.perpImbalanceData);
		this.render();
	}
	setPremiumData(p) {
		this.premiumData = p;
		this.premium.updateData(this.premiumData);
		this.render();
	}

	// ——————————————————————————————————————————————————————————————————————————————
	// Optional incremental APIs if you need them…
	newCandle(c) {
		this.chart.newCandle(c);
		this.render();
	}
	updateCandle(c) {
		this.chart.updateCandle(c);
		this.render();
	}
	newTapeSpeed(p) {
		this.tapeSpeed.newPoint(p);
		this.render();
	}
	updateTapeSpeed(p) {
		this.tapeSpeed.updatePoint(p);
		this.render();
	}
	newPerpImbalance(p) {
		this.perpImbalance.newPoint(p);
		this.render();
	}
	updatePerpImbalance(p) {
		this.perpImbalance.updatePoint(p);
		this.render();
	}
	newPremium(p) {
		this.premium.newPoint(p);
		this.render();
	}
	updatePremium(p) {
		this.premium.updatePoint(p);
		this.render();
	}
}
