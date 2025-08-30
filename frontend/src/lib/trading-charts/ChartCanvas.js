import { Chart } from './Chart.js';
import { TapeSpeed } from './TapeSpeed.js';
import { PerpImbalance } from './PerpImbalance.js';
import { Premium } from './Premium.js';
import { PRICE_PANEL_RATIO, INDICATOR_PANEL_RATIO } from './PixelMapper.js';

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
		this.rightMargin = config.rightMargin ?? 80; // Increased for better label visibility
		
		// Track expected transform state
		this._transformValid = false;
		
		// Use explicit dimensions if provided
		this.initialWidth = config.initialWidth;
		this.initialHeight = config.initialHeight;
		
		// Panel ratios
		this.pricePanelRatio = PRICE_PANEL_RATIO;
		this.indicatorPanelRatio = INDICATOR_PANEL_RATIO;
		
		// Calculate panel heights based on container size
		this._updatePanelHeights();

		// pan offsets
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// core chart objects
		this.chart = new Chart({
			data: (config.data || []).slice().sort((a, b) => a.time - b.time),
			candleStyle: config.candleStyle || 'candles',  // Professional candle styles
			candleUpColor: config.candleUpColor || '#26a69a',  // TradingView green
			candleDownColor: config.candleDownColor || '#ef5350',  // TradingView red
			wickUpColor: config.wickUpColor || '#26a69a',
			wickDownColor: config.wickDownColor || '#ef5350',
			rightMargin: this.rightMargin,
			maxDataPoints: config.maxDataPoints || 10080,  // Pass through maxDataPoints config
			timeScale: this.timeScale  // Share the TimeScale
		});
		
		// Use optimized indicators with Y-axis support
		this.tapeSpeed = new TapeSpeed({
			valueKey: 'raw',
			lineColor: config.tapeSpeedColor || '#fff',
			lineWidth: config.tapeSpeedWidth || 1,
			rightMargin: this.rightMargin,
			showYAxis: true,
			maxDataPoints: config.maxDataPoints || 10080
		});
		
		this.perpImbalance = new PerpImbalance({
			imbKey: 'imb',
			oiKey: 'oi',
			lineColor: config.imbalanceLineColor || '#fff',
			lineWidth: config.imbalanceLineWidth || 1,
			rightMargin: this.rightMargin,
			showYAxis: true,
			maxDataPoints: config.maxDataPoints || 10080
		});
		
		this.premium = new Premium({
			valueKey: 'raw',
			upColor: config.premiumUpColor || '#651319',
			downColor: config.premiumDownColor || '#196513',
			candleWidth: config.premiumWidth || 1,
			rightMargin: this.rightMargin,
			showYAxis: true,
			maxDataPoints: config.maxDataPoints || 10080
		});

		// Use explicit dimensions if provided, otherwise fall back to canvas client dimensions
		const width = this.initialWidth || this.canvas.clientWidth;
		const height = this.initialHeight || this.canvas.clientHeight;
		this.handleResize(width, height);
	}

	// Ensure transform is correct before any rendering operation
	_ensureTransform() {
		// Always set the transform to be safe - this is very fast
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
	}
	
	// allow external code to trigger redraw
	render() {
		this._renderAll();
	}
	
	// Selective rendering methods for performance
	renderChart() {
		// Only render the main price chart
		this._ensureTransform();
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, 0, this.width, this.pricePanelHeight);
		this.ctx.clip();
		
		// Clear just the chart area
		this.ctx.clearRect(0, 0, this.width, this.pricePanelHeight);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, 0, this.width, this.pricePanelHeight);
		
		this.chart.panTimeOffset = this.panTimeOffset;
		this.chart.panPriceOffset = this.panPriceOffset;
		this.chart.render(this.ctx, 0, 0, this.width, this.pricePanelHeight);
		this.ctx.restore();
	}
	
	renderTapeSpeed() {
		// Only render tape speed panel
		const y = this.pricePanelHeight + 1;
		this._ensureTransform();
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, y, this.width, this.indicatorPanelHeight);
		this.ctx.clip();
		
		// Clear and render tape speed
		this.ctx.clearRect(0, y, this.width, this.indicatorPanelHeight);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, y, this.width, this.indicatorPanelHeight);
		
		this.tapeSpeed.render(this.ctx, 0, y, this.width, this.indicatorPanelHeight, this.panTimeOffset);
		this.ctx.restore();
	}
	
	renderPerpImbalance() {
		// Only render perp imbalance panel
		const y = this.pricePanelHeight + 1 + this.indicatorPanelHeight + 1;
		this._ensureTransform();
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, y, this.width, this.imbalancePanelHeight);
		this.ctx.clip();
		
		// Clear and render perp imbalance
		this.ctx.clearRect(0, y, this.width, this.imbalancePanelHeight);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, y, this.width, this.imbalancePanelHeight);
		
		this.perpImbalance.render(this.ctx, 0, y, this.width, this.imbalancePanelHeight, this.panTimeOffset);
		this.ctx.restore();
	}
	
	renderPremium() {
		// Only render premium panel
		const y = this.pricePanelHeight + 1 + this.indicatorPanelHeight + 1 + this.imbalancePanelHeight + 1;
		this._ensureTransform();
		this.ctx.save();
		this.ctx.beginPath();
		this.ctx.rect(0, y, this.width, this.premiumPanelHeight);
		this.ctx.clip();
		
		// Clear and render premium
		this.ctx.clearRect(0, y, this.width, this.premiumPanelHeight);
		this.ctx.fillStyle = '#000';
		this.ctx.fillRect(0, y, this.width, this.premiumPanelHeight);
		
		this.premium.render(this.ctx, 0, y, this.width, this.premiumPanelHeight, this.panTimeOffset);
		this.ctx.restore();
	}

	handleResize(width, height) {
			this.width = width;
		this.height = height;

		// Reset and apply scaling for high-DPR displays
		this.ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.ctx.imageSmoothingEnabled = false;
		this._transformValid = true;

		// Recalculate panel heights based on new canvas size
		this._updatePanelHeights();

		// Update TimeScale dimensions first
		if (this.timeScale) {
			this.timeScale.updateDimensions(this.width, this.rightMargin);
		}

		this.chart.updateDimensions(this.width, this.pricePanelHeight);
		this._updateIndicatorDimensions();
		this._renderAll();

	}

	_updatePanelHeights() {
		// Get the current height of the canvas element
		const containerHeight = this.canvas.clientHeight || this.canvas.height;
		
		// Calculate panel heights based on container size
		// No need to subtract header height here since the container already accounts for it
		
		// Update panel heights
		this.pricePanelHeight = Math.floor(containerHeight * this.pricePanelRatio);
		this.indicatorPanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		this.imbalancePanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		this.premiumPanelHeight = Math.floor(containerHeight * this.indicatorPanelRatio);
		
	}

	_updateIndicatorDimensions() {
		// Ensure we have valid dimensions
		if (!this.width || !this.indicatorPanelHeight || !this.dpr) {
			return;
		}
		
		// Skip if chart or timeScale not ready
		if (!this.chart || !this.timeScale) {
			return;
		}
		
		// Calculate total chart width using TimeScale
		const barTotalWidth = this.timeScale.getBarTotalWidth();
		const maxDataPoints = this.chart.maxDataPoints || 10080;
		
		// Use the same calculation as Chart.js updateDimensions
		const calculatedWidth = maxDataPoints * barTotalWidth;
		const totalWidth = Math.max(this.width * 2, calculatedWidth);
		
		// Update all indicator dimensions
		if (this.tapeSpeed) {
			this.tapeSpeed.updateDimensions(totalWidth, this.width, this.indicatorPanelHeight, this.dpr);
		}
		if (this.perpImbalance) {
			this.perpImbalance.updateDimensions(
				totalWidth,
				this.width,
				this.imbalancePanelHeight,
				this.dpr
			);
		}
		if (this.premium) {
			this.premium.updateDimensions(totalWidth, this.width, this.premiumPanelHeight, this.dpr);
		}
	}

	_renderAll() {
		// Ensure transform is correct
		this._ensureTransform();
		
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

		// Draw separators and render indicator panels
		this.ctx.strokeStyle = '#333';
		this.ctx.lineWidth = 1;

		let y = this.pricePanelHeight;

		// Separator after main chart
		this.ctx.beginPath();
		this.ctx.moveTo(0, y + 0.5);
		this.ctx.lineTo(this.width, y + 0.5);
		this.ctx.stroke();
		y += 1; // for the separator line

		// Tape Speed
		this.tapeSpeed.render(this.ctx, 0, y, this.width, this.indicatorPanelHeight, this.panTimeOffset);
		y += this.indicatorPanelHeight;
		this.ctx.beginPath();
		this.ctx.moveTo(0, y + 0.5);
		this.ctx.lineTo(this.width, y + 0.5);
		this.ctx.stroke();

		// Perp Imbalance
		y += 1; // 1px for the separator line
		this.perpImbalance.render(this.ctx, 0, y, this.width, this.imbalancePanelHeight, this.panTimeOffset);
		y += this.imbalancePanelHeight;
		this.ctx.beginPath();
		this.ctx.moveTo(0, y + 0.5);
		this.ctx.lineTo(this.width, y + 0.5);
		this.ctx.stroke();

		// Premium
		y += 1; // 1px for the separator line
		this.premium.render(this.ctx, 0, y, this.width, this.premiumPanelHeight, this.panTimeOffset);
	}

	// bulk updates with validation
	setData(data) {
		if (!Array.isArray(data)) return;
		this.chart.updateData(data.slice().sort((a, b) => a.time - b.time));
		this._renderAll(); // Ensure a redraw after bulk data update
	}
	setTapeSpeedData(ts) {
		if (!Array.isArray(ts)) return;
		this.tapeSpeed.updateData(ts);
		this._renderAll(); // Ensure a redraw
	}
	setPerpImbalanceData(pi) {
		if (!Array.isArray(pi)) return;
		this.perpImbalance.updateData(pi);
		this._renderAll(); // Ensure a redraw
	}
	setPremiumData(p) {
		if (!Array.isArray(p)) return;
		this.premium.updateData(p);
		this._renderAll(); // Ensure a redraw
	}

	// incremental APIs with validation
	newCandle(c) {
		if (!c || typeof c.time !== 'number') return;
		this.chart.newCandle(c);
		// Sync indicators' data arrays with chart data
		this.syncIndicatorData();
	}
	updateCandle(c) {
		if (!c || typeof c.time !== 'number') return;
		this.chart.updateCandle(c);
		// Sync indicators' data arrays with chart data
		this.syncIndicatorData();
	}
	newBands(p) {
		if (!p || typeof p.time !== 'number') return;
		this.chart.newBands(p);
	}
	newTapeSpeed(p) {
		if (!p || typeof p.time !== 'number') return;
		this.tapeSpeed.addNewPoint(p);
		this.syncIndicatorData();
		this.renderTapeSpeed();
	}
	updateTapeSpeed(p) {
		if (!p || typeof p.time !== 'number') return;
		this.tapeSpeed.updatePoint(p);
		this.renderTapeSpeed();
	}
	newPerpImbalance(p) {
		if (!p || typeof p.time !== 'number') return;
		this.perpImbalance.addNewPoint(p);
		this.renderPerpImbalance();
	}
	updatePerpImbalance(p) {
		if (!p || typeof p.time !== 'number') return;
		this.perpImbalance.updatePoint(p);
		this.renderPerpImbalance();
	}
	newPremium(p) {
		if (!p || typeof p.time !== 'number') return;
		this.premium.addNewPoint(p);
		this.renderPremium();
	}
	updatePremium(p) {
		if (!p || typeof p.time !== 'number') return;
		this.premium.updatePoint(p);
		this.renderPremium();
	}
	
	// Sync indicator data arrays with chart data for consistent positioning
	syncIndicatorData() {
		if (this.timeScale && this.chart) {
			// Update TimeScale with chart's data
			this.timeScale.setData(this.chart.data);
		}
	}

	// Clean up resources
	setBandsEnabled(enabled) {
		if (this.chart) {
			this.chart.setBandsEnabled(enabled);
			this.render(); // Re-render the entire chart
		}
	}

	dispose() {
		// Dispose chart
		if (this.chart && this.chart.dispose) {
			this.chart.dispose();
		}
		
		// Dispose indicators
		if (this.tapeSpeed) {
			this.tapeSpeed.dispose();
		}
		if (this.perpImbalance) {
			this.perpImbalance.dispose();
		}
		if (this.premium) {
			this.premium.dispose();
		}
		
		// Clear TimeScale
		this.timeScale = null;
		
		// Clear canvas references
		this.canvas = null;
		this.ctx = null;
	}
}
