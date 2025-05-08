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
	 *   - rightMargin: space for Y-axis labels
	 */
	constructor(canvas, config = {}) {
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;
		this.rightMargin = config.rightMargin ?? 40;

		// panel heights
		this.pricePanelHeight = PRICE_PANEL_HEIGHT / window.devicePixelRatio;
		this.indicatorPanelHeight = INDICATOR_PANEL_HEIGHT / window.devicePixelRatio;
		this.imbalancePanelHeight = INDICATOR_PANEL_HEIGHT / window.devicePixelRatio;
		this.premiumPanelHeight = INDICATOR_PANEL_HEIGHT / window.devicePixelRatio;

		// core chart objects
		this.chart = new Chart({
			data: (config.data || []).slice().sort((a, b) => a.time - b.time),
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
		this.handleResize();
		window.addEventListener('resize', () => this.handleResize());
	}

	// allow external code to trigger redraw
	render() {
		this._renderAll();
	}

	handleResize() {
		this._resizeCanvas();
		this._updateIndicatorDimensions();
		this._renderAll();
	}

	_resizeCanvas() {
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

		this.chart.updateDimensions(this.width, this.pricePanelHeight);
	}

	_updateIndicatorDimensions() {
		const totalWidth = this.chart.offscreenCanvas.width / this.dpr;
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
	}
	setTapeSpeedData(ts) {
		this.tapeSpeed.updateData(ts);
	}
	setPerpImbalanceData(pi) {
		this.perpImbalance.updateData(pi);
	}
	setPremiumData(p) {
		this.premium.updateData(p);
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
		this.tapeSpeed.updateCurrentPoint(p);
	}
	newPerpImbalance(p) {
		this.perpImbalance.addNewPoint(p);
	}
	updatePerpImbalance(p) {
		this.perpImbalance.updatePoint(p);
	}
	newPremium(p) {
		this.premium.newPremium(p);
	}
	updatePremium(p) {
		this.premium.updatePremium(p);
	}
}
