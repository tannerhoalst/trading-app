import { OrderBookRenderer } from '../renderers/OrderBookRenderer.js';
import { AXIS_SEPARATOR_COLOR, CHART_FONT_FAMILY } from '../renderers/axisStyle.js';
import { renderCandles } from '../renderers/Candles.js';
import { PANEL_CONFIG, INDICATOR_LABELS } from './panels.js';
/**
 * ChartRenderer - Professional chart rendering following TradingView architecture
 *
 * Key improvements:
 * - Uses TimeScale with proper logical/visual coordinate separation
 * - Efficient viewport culling (only renders visible elements)
 * - Clean separation of data, transformation, and rendering layers
 * - Proper double buffering for flicker-free updates
 */

import { DataSeries } from './DataSeries.js';
import { TimeScale } from './TimeScale.js';
import { TIMEFRAMES } from '../../market/timeframes.js';
import { YAxis } from '../renderers/YAxis.js';
import { ScalingEngine } from './ScalingEngine.js';
import { RollingBandsRenderer } from '../renderers/RollingBandsRenderer.js';
import { OpenInterestRenderer } from '../renderers/OpenInterestRenderer.js';
import { TapeSpeedRenderer } from '../renderers/TapeSpeedRenderer.js';
import { HurstIndicator } from '../renderers/HurstIndicator.js';
import { FundingIndicator } from '../renderers/FundingIndicator.js';
import { OpenInterestProfileRenderer } from '../renderers/OpenInterestProfileRenderer.js';
import { UsSessionRangeRenderer } from '../renderers/UsSessionRangeRenderer.js';

const BAND_GUIDE_OFFSET_BARS = 3;

const isDev = import.meta.env?.DEV && import.meta.env?.VITE_CHART_DEBUG === 'true';
const debug = (...args) => {
	if (isDev) {
		console.debug(...args);
	}
};

export class ChartRenderer {
	constructor(canvas, config = {}) {
		// Canvas setup
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d', { alpha: false }); // Opaque for better performance
		if (!this.ctx) {
			throw new Error('[ChartRenderer] Failed to get 2D context from main canvas');
		}
		this.dpr = window.devicePixelRatio || 1;

		// Double buffering with OffscreenCanvas (no fallback - modern browsers only)
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCanvas.width = canvas.width;
		this.offscreenCanvas.height = canvas.height;
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		if (!this.offscreenCtx) {
			throw new Error('[ChartRenderer] Failed to get 2D context from offscreen canvas');
		}

		// Dimensions
		this.width = config.width || canvas.width / this.dpr;
		this.height = config.height || canvas.height / this.dpr;
		this.rightMargin = config.rightMargin || 80;
		// Data management
		this.dataSeries = new DataSeries();

		this.timeframe = '5m';
		this.hurstEnabled = true;
		this.orderBookEnabled = false;
		// Panel heights (must be calculated first)
		this.updatePanelHeights();

		// Time scale (horizontal axis)
		this.timeScale = new TimeScale({
			width: this.width,
			rightMargin: this.rightMargin
		});

		// Price scale (vertical axis for main chart)
		// Initialize with default values, will be updated when data is loaded
		this.priceScale = new ScalingEngine({
			startTimeMs: Date.now() - 3600000, // 1 hour ago
			endTimeMs: Date.now(),
			minPrice: 0,
			maxPrice: 100000,
			width: this.width,
			height: this.panels.price.height,
			rightMargin: this.rightMargin,
			priceMargin: 0.1
		});
		this.yAxis = new YAxis({
			currentPriceBoxColor: config.currentPriceColor,
			currentPriceTextColor: config.currentPriceTextColor || '#ffffff',
			currentPriceLineColor: config.lastPriceLineColor
		});

		this.rollingBandsRenderer = new RollingBandsRenderer({
			lineColor: '#555',
			lineDash: [4, 4]
		});
		this.rollingBandsEnabled = config.rollingBandsEnabled ?? false;
		this.openInterestProfileRenderer = new OpenInterestProfileRenderer();
		this.openInterestProfileEnabled = config.openInterestProfileEnabled ?? false;
		this.usSessionRangeRenderer = new UsSessionRangeRenderer();
		this.usSessionRangeEnabled = config.usSessionRangeEnabled ?? false;
		this.lastPriceEnabled = config.lastPriceEnabled ?? false;

		const indicatorOptions = {
			rightMargin: this.rightMargin,
			valueBoxColor: config.currentPriceColor
		};
		this.indicators = {
			cvd: new OpenInterestRenderer(indicatorOptions),
			tapeSpeed: new TapeSpeedRenderer(indicatorOptions),
			funding: new FundingIndicator(indicatorOptions),
			hurst: new HurstIndicator(indicatorOptions),
			obi: new OrderBookRenderer('obi', indicatorOptions),
			ofi: new OrderBookRenderer('ofi', indicatorOptions)
		};

		// Rendering state
		this.renderPending = false;
		this.animationFrame = null;
		this.destroyed = false;
		this.lastRenderTime = 0;
		this.renderListeners = new Set();

		// Initialize canvas
		this.setupCanvas();
	}

	/**
	 * Setup canvas with proper DPR handling
	 */
	setupCanvas() {
		// Set actual canvas size (device pixels)
		this.canvas.width = this.width * this.dpr;
		this.canvas.height = this.height * this.dpr;
		this.offscreenCanvas.width = this.width * this.dpr;
		this.offscreenCanvas.height = this.height * this.dpr;

		// Set display size (CSS pixels)
		this.canvas.style.width = `${this.width}px`;
		this.canvas.style.height = `${this.height}px`;

		// Re-get contexts after resize (canvas resize clears the context)
		this.ctx = this.canvas.getContext('2d', { alpha: false });
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');

		if (!this.ctx || !this.offscreenCtx) {
			console.error('[ChartRenderer] Lost context after canvas resize');
			return;
		}

		// Scale for DPR
		this.ctx.scale(this.dpr, this.dpr);
		this.offscreenCtx.scale(this.dpr, this.dpr);
	}

	/**
	 * Update panel heights based on window size
	 */
	updatePanelHeights() {
		this.panels = {};
		let offset = 0;
		const extra = {};
		if (this.hurstEnabled && this.timeframe === '5m') extra.hurst = { ratio: 0.09 };
		if (this.orderBookEnabled) {
			extra.obi = { ratio: 0.09 };
			extra.ofi = { ratio: 0.09 };
		}
		const layout = { ...PANEL_CONFIG, ...extra };
		layout.price = {
			ratio:
				PANEL_CONFIG.price.ratio - Object.values(extra).reduce((sum, pane) => sum + pane.ratio, 0)
		};
		for (const [name, config] of Object.entries(layout)) {
			const end = offset + this.height * config.ratio;
			this.panels[name] = { y: Math.round(offset), height: Math.round(end) - Math.round(offset) };
			offset = end;
		}
	}

	setTimeframe(timeframe) {
		this.timeframe = timeframe;
		this.resize(this.width, this.height);
	}

	setHurstEnabled(enabled) {
		if (this.hurstEnabled === enabled) return;
		this.hurstEnabled = enabled;
		if (this.timeframe === '5m') this.resize(this.width, this.height);
	}

	setOpenInterestChangesEnabled(enabled) {
		if (this.indicators.cvd.showChanges === enabled) return;
		this.indicators.cvd.showChanges = enabled;
		this.render();
	}

	setOrderBookEnabled(enabled) {
		this.orderBookEnabled = enabled;
		this.resize(this.width, this.height);
	}
	setOrderBook(store, band = 0, normalized = true) {
		for (const key of ['obi', 'ofi']) {
			Object.assign(this.indicators[key], {
				rows: store.rows,
				status: store.status,
				band,
				normalized
			});
		}
		this.render();
	}

	/**
	 * Add or update data (compatibility with Chart.svelte)
	 */
	addData(data) {
		if (Array.isArray(data)) {
			// Historical data load
			debug('[ChartRenderer] Loading', data.length, 'bars');
			this.dataSeries.loadBars(data);
			debug('[ChartRenderer] After loading, DataSeries has', this.dataSeries.bars.length, 'bars');
		} else {
			// Single bar update
			this.dataSeries.addBar(data);
		}
		this.timeScale.setData(this.dataSeries.bars);
		this.updatePriceScale();
		this.render();
	}

	/**
	 * Update existing candle (real-time updates)
	 */
	patchData(bars, removed, overlaysChanged = false) {
		if (this.dataSeries.applyPatch(bars, removed)) {
			this.timeScale.setData(this.dataSeries.bars);
		} else if (!overlaysChanged) {
			const visible = this.timeScale.getVisibleData();
			// Blended backgrounds and VWAP paths use one neighbor. Axis labels can use the latest closed bar.
			const affectsDrawing = this.dataSeries.lastPatch.indices.some(
				(i) =>
					(i >= visible.fromIndex - 1 && i <= visible.toIndex + 1) ||
					i >= this.dataSeries.length - 2
			);
			if (!affectsDrawing) return;
		}
		this.render();
	}

	updateCandle(bar) {
		this.dataSeries.updateLastBar(bar);
		this.timeScale.setData(this.dataSeries.bars);
		this.updatePriceScale();
		this.render();
	}

	/**
	 * Update indicators (compatibility method)
	 */
	updateIndicators(time, indicators) {
		// Find the bar with this timestamp and update its indicators
		const bar = this.dataSeries.getBarByTime(time);
		if (bar) {
			this.dataSeries.updateIndicators(time, indicators);
			this.render();
		}
	}

	/**
	 * Update single indicator (compatibility method)
	 */
	updateIndicator(time, name, value) {
		// Find the bar with this timestamp and update the indicator
		const bar = this.dataSeries.getBarByTime(time);
		if (bar) {
			this.dataSeries.updateIndicator(time, name, value);
			this.render();
		}
	}

	getBookTooltip(x, y) {
		for (const name of ['obi', 'ofi']) {
			const panel = this.panels[name];
			if (panel && y >= panel.y && y < panel.y + panel.height) {
				const index = Math.round(this.timeScale.xToIndex(x));
				return this.indicators[name].tooltip(this.dataSeries.bars[index]?.time);
			}
		}
		return '';
	}

	/** Resolve the numerical Y-axis value under a canvas cursor. */
	getCursorReadout(x, y) {
		if (!Number.isFinite(x) || !Number.isFinite(y) || x < 0 || x > this.width) return null;

		const entry = Object.entries(this.panels).find(([, panel], index, panels) => {
			const isLast = index === panels.length - 1;
			return y >= panel.y && (y < panel.y + panel.height || (isLast && y <= this.height));
		});
		if (!entry) return null;

		const [panelName, panel] = entry;
		const localY = Math.max(0, Math.min(panel.height, y - panel.y));
		let readout;
		let backgroundColor = '#334155';

		if (panelName === 'price') {
			if (!this.dataSeries?.bars?.length) return null;
			const value = this.priceScale.yToPrice(localY);
			readout = {
				value,
				text: this.yAxis.formatValue(value, { isPrice: true })
			};
			backgroundColor = this.yAxis.currentPriceBoxColor;
		} else {
			readout = this.indicators[panelName]?.getCursorReadout?.(localY, panel.height) ?? null;
			backgroundColor = this.indicators[panelName]?.valueBoxColor || backgroundColor;
		}

		if (!readout || !Number.isFinite(readout.value) || !readout.text) return null;
		return {
			...readout,
			panelName,
			panelTop: panel.y,
			panelBottom: panel.y + panel.height,
			axisX: this.width - this.rightMargin,
			axisWidth: this.rightMargin,
			backgroundColor
		};
	}

	/**
	 * Force immediate render
	 */
	forceRender() {
		this.renderImmediate();
	}

	setRollingBandsEnabled(enabled) {
		this.rollingBandsEnabled = enabled;
		this.updatePriceScale();
		this.render();
	}

	setOpenInterestProfile(profile) {
		this.openInterestProfileRenderer.setProfile(profile);
		if (this.openInterestProfileEnabled) this.render();
	}

	setOpenInterestProfileEnabled(enabled) {
		this.openInterestProfileEnabled = enabled;
		this.render();
	}

	setUsSessionRangeEnabled(enabled) {
		this.usSessionRangeEnabled = enabled;
		this.render();
	}

	setLastPriceEnabled(enabled) {
		this.lastPriceEnabled = enabled;
		this.render();
	}

	/**
	 * Clear all chart data
	 */
	resetMarket(priceDecimals) {
		this.openInterestProfileRenderer.setProfile(null);
		this.usSessionRangeRenderer.clear();
		this.yAxis.priceDecimals = priceDecimals;
		this.yAxis.setCurrentValue(null);
		this.priceScale.updatePriceRange(0, 1);
		this.clearData();
	}

	clearData() {
		debug('[ChartRenderer] Clearing all data');
		this.setFeatureOverlays([]);
		this.dataSeries.clear();
		this.timeScale.reset();
		this.render();
	}

	/**
	 * Set visible bars for the current timeframe
	 */
	setVisibleBars(barCount) {
		debug('[ChartRenderer] Setting visible bars to:', barCount);
		if (barCount > 0) {
			this.timeScale.setVisibleBarCount(barCount);
			this.updatePriceScale();
			this.render();
		}
	}

	/**
	 * Dispose/cleanup
	 */
	dispose() {
		this.destroy();
	}

	onRender(callback) {
		this.renderListeners.add(callback);
		return () => this.renderListeners.delete(callback);
	}

	setFeatureOverlays(usSessionRanges) {
		this.usSessionRangeRenderer.setRanges(usSessionRanges);
	}

	viewportChanged() {
		this.updatePriceScale();
		this.render();
	}

	panBy(pixels) {
		this.timeScale.scrollBy(pixels);
		this.viewportChanged();
	}

	zoomAt(scale, x) {
		this.timeScale.zoom(scale, x);
		this.viewportChanged();
	}

	resetView(fit = false) {
		if (fit) this.timeScale.fitContent();
		else this.timeScale.scrollToRealtime();
		this.viewportChanged();
	}

	/**
	 * Update price scale based on visible data
	 */
	updatePriceScale() {
		const visible = this.timeScale.getVisibleData();
		if (visible.data.length === 0) return;

		// Find price range
		let minPrice = Infinity;
		let maxPrice = -Infinity;

		for (const bar of visible.data) {
			if (bar.low < minPrice) minPrice = bar.low;
			if (bar.high > maxPrice) maxPrice = bar.high;
			// Fit the outer bands alongside candles, using the same availability rules as drawing.
			const overlays = [this.rollingBandsEnabled ? bar.rollingBands : null];
			for (const bands of overlays) {
				if (!bands || !Number.isFinite(bands.vwap) || bands.vwap <= 0) continue;
				for (const value of [bands.upperBand, bands.lowerBand]) {
					if (!Number.isFinite(value) || value <= 0) continue;
					minPrice = Math.min(minPrice, value);
					maxPrice = Math.max(maxPrice, value);
				}
			}
		}

		// Update ScalingEngine with new price range
		this.priceScale.updatePriceRange(minPrice, maxPrice);
	}

	reserveBandLabelSpace() {
		if (!this.rollingBandsEnabled || !this.timeScale.followingLive || !this.dataSeries.length)
			return;
		const guideX = this.timeScale.indexToX(this.dataSeries.length - 1 + BAND_GUIDE_OFFSET_BARS);
		const available = this.timeScale.getChartWidth() - guideX;
		const labelWidth = 76;
		if (available >= labelWidth) return;
		const shift = (labelWidth - available) / this.timeScale.getBarTotalWidth();
		const { from, to } = this.timeScale.logicalRange;
		this.timeScale.setRange(from + shift, to + shift);
	}

	/**
	 * Main render method with request animation frame batching
	 */
	render() {
		if (this.destroyed || this.animationFrame !== null) return;

		this.renderPending = true;
		this.animationFrame = requestAnimationFrame(() => {
			this.animationFrame = null;
			this.renderPending = false;
			if (this.destroyed) return;
			this.renderImmediate();
		});
	}

	/**
	 * Immediate render (bypasses RAF batching)
	 */
	renderImmediate() {
		if (this.destroyed) return;

		// Safety checks
		if (!this.offscreenCtx || !this.ctx) {
			console.warn('[ChartRenderer] Cannot render - context is null');
			return;
		}

		this.reserveBandLabelSpace();
		this.updatePriceScale();
		const ctx = this.offscreenCtx;

		// Clear canvas
		ctx.fillStyle = '#000';
		ctx.fillRect(0, 0, this.width, this.height);

		// Render each panel
		this.renderPricePanel(ctx);
		this.renderIndicatorPanel(ctx, 'cvd');
		this.renderIndicatorPanel(ctx, 'tapeSpeed');
		this.renderIndicatorPanel(ctx, 'funding');
		this.renderIndicatorPanel(ctx, 'hurst');
		this.renderIndicatorPanel(ctx, 'obi');
		this.renderIndicatorPanel(ctx, 'ofi');

		// Copy to main canvas (atomic operation prevents flicker)
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.drawImage(this.offscreenCanvas, 0, 0, this.width, this.height);
		for (const listener of this.renderListeners) listener();
	}

	/**
	 * Render main price panel with candles
	 */
	renderPricePanel(ctx) {
		const panel = this.panels.price;
		const visible = this.timeScale.getVisibleData();

		// Panel background
		ctx.fillStyle = '#000';
		ctx.fillRect(0, panel.y, this.width, panel.height);

		// Clip to panel
		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, this.width - this.rightMargin, panel.height);
		ctx.clip();

		if (visible.data.length > 0) {
			// Draw OI changes at price behind candles so market structure remains legible.
			if (this.openInterestProfileEnabled) {
				this.openInterestProfileRenderer.render(
					ctx,
					panel,
					this.width - this.rightMargin,
					this.priceScale
				);
			}

			if (this.usSessionRangeEnabled) {
				this.usSessionRangeRenderer.renderFill(
					ctx,
					this.dataSeries.bars,
					this.timeScale,
					this.priceScale,
					panel,
					this.width - this.rightMargin
				);
			}

			// Render candles
			renderCandles(ctx, visible, panel, this);

			if (this.rollingBandsEnabled) {
				this.renderRollingBands(ctx, visible, panel);
			}

			if (this.usSessionRangeEnabled) {
				this.usSessionRangeRenderer.renderOutline(
					ctx,
					this.dataSeries.bars,
					this.timeScale,
					this.priceScale,
					panel,
					this.width - this.rightMargin
				);
			}

			// Render volume bars (if needed)
			// this.renderVolume(ctx, visible, panel);
		}

		ctx.restore();

		// Render Y-axis (price scale)
		this.renderPriceAxis(ctx, panel);

		// Panel separator
		this.renderPanelSeparator(ctx, panel.y + panel.height);
	}

	/**
	 * Render deviation bands
	 */
	renderRollingBands(ctx, visible, panel) {
		const renderer = this.rollingBandsRenderer;
		// Keep missing observations so paths cannot bridge unavailable band data.
		const toBand = (bar) => {
			const values = bar.rollingBands ?? {};
			return {
				time: bar.time,
				vwap: values.vwap,
				inner_upper: values.innerUpperBand,
				inner_lower: values.innerLowerBand,
				outer_upper: values.upperBand,
				outer_lower: values.lowerBand
			};
		};
		const bands = visible.data.map(toBand);
		const xPositions = new Map(
			visible.data.map((bar, i) => [bar.time, this.timeScale.indexToX(visible.fromIndex + i)])
		);
		const yMapper = (value) => panel.y + this.priceScale.priceToY(value);
		renderer.render(ctx, bands, (time) => xPositions.get(time), yMapper);

		const latest = this.dataSeries.bars.at(-1);
		if (!latest) return;
		renderer.renderLabels(
			ctx,
			toBand(latest),
			this.timeScale.indexToX(this.dataSeries.length - 1 + BAND_GUIDE_OFFSET_BARS),
			yMapper,
			panel,
			this.width - this.rightMargin
		);
	}

	/**
	 * Render candlesticks
	 */

	/**
	 * Render price axis (Y-axis)
	 */
	renderPriceAxis(ctx, panel) {
		// Background
		ctx.fillStyle = '#000';
		ctx.fillRect(this.width - this.rightMargin, panel.y, this.rightMargin, panel.height);

		// Get current price for highlight
		const lastBar = this.dataSeries.getLastBar();
		const currentPrice = lastBar?.close;

		// Set Y-axis range and render
		this.yAxis.updateRange(this.priceScale.minPrice, this.priceScale.maxPrice);
		this.yAxis.setCurrentValue(Number.isFinite(currentPrice) ? currentPrice : null);

		this.yAxis.render(ctx, this.width - this.rightMargin, panel.y, this.rightMargin, panel.height, {
			showGrid: true,
			gridWidth: this.width - this.rightMargin,
			showCurrentValue: true,
			showCurrentLine: this.lastPriceEnabled,
			formatOptions: { isPrice: true }
		});
	}

	/**
	 * Render indicator panel
	 */
	renderIndicatorPanel(ctx, indicatorName) {
		const panel = this.panels[indicatorName];
		const indicator = this.indicators[indicatorName];

		if (!indicator || !panel) return;

		// Set data and time scale
		indicator.setDataSeries(this.dataSeries);
		indicator.setTimeScale(this.timeScale);
		indicator.intervalMs = TIMEFRAMES[this.timeframe] * 1000;

		// Render indicator
		indicator.render(ctx, 0, panel.y, this.width, panel.height);
		this.renderIndicatorLabel(
			ctx,
			panel,
			indicator.getLabel?.() ?? INDICATOR_LABELS[indicatorName]
		);

		// Panel separator
		this.renderPanelSeparator(ctx, panel.y + panel.height);
	}

	/**
	 * Render a quiet, persistent pane title above the indicator artwork.
	 */
	renderIndicatorLabel(ctx, panel, label) {
		if (!label) return;

		ctx.save();
		const fontSize = 11;
		const padding = 2;
		ctx.font = `500 ${fontSize}px ${CHART_FONT_FAMILY}`;
		const y = panel.y + 5;
		const labelHeight = fontSize + padding * 2;
		const labelWidth = Math.ceil(ctx.measureText(label).width) + padding * 2;
		const plotRight = this.width - this.rightMargin;
		const x = Math.max(8, plotRight - labelWidth - 8);

		ctx.fillStyle = 'rgba(8, 10, 13, 0.82)';
		ctx.beginPath();
		ctx.roundRect(x, y, labelWidth, labelHeight, 3);
		ctx.fill();

		ctx.fillStyle = 'rgba(226, 232, 240, 0.78)';
		ctx.textAlign = 'left';
		ctx.textBaseline = 'top';
		ctx.fillText(label, x + padding, y + padding);
		ctx.restore();
	}

	/**
	 * Render panel separator line
	 */
	renderPanelSeparator(ctx, y) {
		ctx.save();
		ctx.fillStyle = AXIS_SEPARATOR_COLOR;
		const pixelRatio = ctx.getTransform?.().d || this.dpr || 1;
		// Keep the one-physical-pixel divider inside this pane so the next pane cannot erase it.
		ctx.fillRect(0, (Math.round(y * pixelRatio) - 1) / pixelRatio, this.width, 1 / pixelRatio);
		ctx.restore();
	}

	/**
	 * Handle resize
	 */
	resize(width, height) {
		this.width = width;
		this.height = height;
		this.dpr = window.devicePixelRatio || 1;

		// Update canvas
		this.setupCanvas();

		// Update panel heights
		this.updatePanelHeights();

		// Update time scale
		this.timeScale.resize(width, this.rightMargin);

		// Update price scale
		this.priceScale.updateDimensions(width, this.panels.price.height);
		this.updatePriceScale();

		// Force render
		this.renderImmediate();
	}

	/**
	 * Cleanup
	 */
	destroy() {
		if (this.destroyed) return;
		this.destroyed = true;
		this.renderListeners.clear();
		if (this.animationFrame !== null) {
			cancelAnimationFrame(this.animationFrame);
			this.animationFrame = null;
		}
		this.renderPending = false;

		// Clear references
		this.canvas = null;
		this.ctx = null;
		this.offscreenCanvas = null;
		this.offscreenCtx = null;
		this.dataSeries = null;
		this.timeScale = null;
		this.priceScale = null;
		this.yAxis = null;
		this.openInterestProfileRenderer = null;
		this.usSessionRangeRenderer = null;

		// Destroy indicators
		for (const indicator of Object.values(this.indicators)) {
			if (indicator.destroy) indicator.destroy();
		}
		this.indicators = null;
	}
}
