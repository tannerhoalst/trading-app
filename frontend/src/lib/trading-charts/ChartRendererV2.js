/**
 * ChartRendererV2 - Professional chart rendering following TradingView architecture
 *
 * Key improvements:
 * - Uses TimeScaleV2 with proper logical/visual coordinate separation
 * - Efficient viewport culling (only renders visible elements)
 * - Clean separation of data, transformation, and rendering layers
 * - Proper double buffering for flicker-free updates
 */

import { DataSeries } from './DataSeries.js';
import { TimeScaleV2 } from './TimeScaleV2.js';
import { YAxis } from './YAxis.js';
import { ScalingEngine } from './ScalingEngine.js';
import { DeviationBands } from './DeviationBands.js';
import { IndependentAnchoredVwapRenderer } from './IndependentAnchoredVwap.js';
import { TapeSpeedIndicator } from './indicators/TapeSpeedIndicator.js';
import { PerpImbalanceIndicator } from './indicators/PerpImbalanceIndicator.js';
import { LeverageExhaustionIndicator } from './indicators/LeverageExhaustionIndicator.js';
import { VolumeProfileRenderer } from './VolumeProfileRenderer.js';
import { UsSessionRangeRenderer } from './UsSessionRangeRenderer.js';

const isDev = import.meta.env?.DEV && import.meta.env?.VITE_CHART_DEBUG === 'true';
const debug = (...args) => {
	if (isDev) {
		console.debug(...args);
	}
};

// Panel height configuration
const PANEL_CONFIG = {
	price: { ratio: 0.73 },
	tapeSpeed: { ratio: 0.09 },
	perpImbalance: { ratio: 0.09 },
	leverageExhaustion: { ratio: 0.09 }
};

const INDICATOR_LABELS = {
	tapeSpeed: 'Tape Speed',
	perpImbalance: 'Perp–Spot Reversal (3h / 5d)  ·  Open Interest',
	leverageExhaustion: 'Leverage Exhaustion (15m / 5d)'
};

export class ChartRendererV2 {
	constructor(canvas, config = {}) {
		// Canvas setup
		this.canvas = canvas;
		this.ctx = canvas.getContext('2d', { alpha: false }); // Opaque for better performance
		if (!this.ctx) {
			throw new Error('[ChartRendererV2] Failed to get 2D context from main canvas');
		}
		this.dpr = window.devicePixelRatio || 1;

		// Double buffering with OffscreenCanvas (no fallback - modern browsers only)
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCanvas.width = canvas.width;
		this.offscreenCanvas.height = canvas.height;
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		if (!this.offscreenCtx) {
			throw new Error('[ChartRendererV2] Failed to get 2D context from offscreen canvas');
		}

		// Dimensions
		this.width = config.width || canvas.width / this.dpr;
		this.height = config.height || canvas.height / this.dpr;
		this.rightMargin = config.rightMargin || 80;
		// Data management
		this.dataSeries = new DataSeries();

		// Panel heights (must be calculated first)
		this.updatePanelHeights();

		// Time scale (horizontal axis)
		this.timeScale = new TimeScaleV2({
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
			currentPriceBoxColor: config.currentPriceColor || '#1e3a8a',
			currentPriceTextColor: config.currentPriceTextColor || '#ffffff'
		});

		// Deviation bands renderer
		this.bandsRenderer = new DeviationBands({
			lineColor: config.bandsLineColor || '#333',
			lineWidth: config.bandsLineWidth || 1
		});
		this.independentVwapRenderer = new IndependentAnchoredVwapRenderer();
		this.bandsEnabled = config.bandsEnabled || false;
		this.volumeProfileRenderer = new VolumeProfileRenderer();
		this.volumeProfileEnabled = config.volumeProfileEnabled ?? true;
		this.usSessionRangeRenderer = new UsSessionRangeRenderer();
		this.usSessionRangeEnabled = config.usSessionRangeEnabled ?? true;

		// Indicators
		this.indicators = {
			tapeSpeed: new TapeSpeedIndicator({
				rightMargin: this.rightMargin,
				color: config.tapeSpeedColor || '#b59a68',
				lineWidth: config.tapeSpeedWidth || 1.25,
				valueBoxColor: config.tapeSpeedValueColor || '#334155'
			}),
			perpImbalance: new PerpImbalanceIndicator({
				rightMargin: this.rightMargin,
				valueBoxColor: config.perpImbalanceValueColor || '#3730a3'
			}),
			leverageExhaustion: new LeverageExhaustionIndicator({
				rightMargin: this.rightMargin,
				valueBoxColor: config.leverageExhaustionValueColor || '#1e3a8a'
			})
		};

		// Rendering state
		this.renderPending = false;
		this.animationFrame = null;
		this.destroyed = false;
		this.lastRenderTime = 0;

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
			console.error('[ChartRendererV2] Lost context after canvas resize');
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
		this.panels = {
			price: {
				y: 0,
				height: Math.floor(this.height * PANEL_CONFIG.price.ratio)
			},
			tapeSpeed: {
				y: Math.floor(this.height * PANEL_CONFIG.price.ratio),
				height: Math.floor(this.height * PANEL_CONFIG.tapeSpeed.ratio)
			},
			perpImbalance: {
				y: Math.floor(this.height * (PANEL_CONFIG.price.ratio + PANEL_CONFIG.tapeSpeed.ratio)),
				height: Math.floor(this.height * PANEL_CONFIG.perpImbalance.ratio)
			},
			leverageExhaustion: {
				y: Math.floor(
					this.height *
						(PANEL_CONFIG.price.ratio +
							PANEL_CONFIG.tapeSpeed.ratio +
							PANEL_CONFIG.perpImbalance.ratio)
				),
				height: Math.floor(this.height * PANEL_CONFIG.leverageExhaustion.ratio)
			}
		};
	}

	/**
	 * Add or update data (compatibility with Chart.svelte)
	 */
	addData(data) {
		if (Array.isArray(data)) {
			// Historical data load
			debug('[ChartRendererV2] Loading', data.length, 'bars');
			this.dataSeries.loadBars(data);
			debug('[ChartRendererV2] After loading, DataSeries has', this.dataSeries.bars.length, 'bars');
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
	updateCandle(bar) {
		this.dataSeries.updateLastBar(bar);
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
			for (const [name, value] of Object.entries(indicators)) {
				bar[name] = value;
			}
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
			bar[name] = value;
			this.render();
		}
	}

	setRelativeRanges() {
		this.render();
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
		let readout = null;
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

	/**
	 * Set bands enabled (compatibility method)
	 */
	setBandsEnabled(enabled) {
		this.bandsEnabled = enabled;
		this.render();
	}

	setVolumeProfile(profile) {
		this.volumeProfileRenderer.setProfile(profile);
		this.render();
	}

	setVolumeProfileEnabled(enabled) {
		this.volumeProfileEnabled = enabled;
		this.render();
	}

	setUsSessionRangeEnabled(enabled) {
		this.usSessionRangeEnabled = enabled;
		this.render();
	}

	/**
	 * Clear all chart data
	 */
	clearData() {
		debug('[ChartRendererV2] Clearing all data');
		this.dataSeries.clear();
		this.timeScale.reset();
		this.render();
	}

	/**
	 * Set visible bars for the current timeframe
	 */
	setVisibleBars(barCount) {
		debug('[ChartRendererV2] Setting visible bars to:', barCount);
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
		}

		// Update ScalingEngine with new price range
		this.priceScale.updatePriceRange(minPrice, maxPrice);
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
			console.warn('[ChartRendererV2] Cannot render - context is null');
			return;
		}

		const ctx = this.offscreenCtx;

		// Clear canvas
		ctx.fillStyle = '#000';
		ctx.fillRect(0, 0, this.width, this.height);

		// Render each panel
		this.renderPricePanel(ctx);
		this.renderIndicatorPanel(ctx, 'tapeSpeed');
		this.renderIndicatorPanel(ctx, 'perpImbalance');
		this.renderIndicatorPanel(ctx, 'leverageExhaustion');

		// Copy to main canvas (atomic operation prevents flicker)
		this.ctx.clearRect(0, 0, this.width, this.height);
		this.ctx.drawImage(this.offscreenCanvas, 0, 0, this.width, this.height);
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
			// Draw volume at price behind candles so market structure remains legible.
			if (this.volumeProfileEnabled) {
				this.volumeProfileRenderer.render(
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
			this.renderCandles(ctx, visible, panel);

			// Render deviation bands if enabled
			if (this.bandsEnabled) {
				this.renderDeviationBands(ctx, visible, panel);
				this.independentVwapRenderer.render(
					ctx,
					this.dataSeries.bars,
					this.timeScale,
					this.priceScale,
					panel,
					this.width - this.rightMargin
				);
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
	renderDeviationBands(ctx, visible, panel) {
		// Prepare bands data with the expected structure
		const bandsData = [];

		for (let i = 0; i < visible.data.length; i++) {
			const bar = visible.data[i];
			// Check if this bar has band data
			if (bar.vwap !== null && bar.vwap !== undefined && bar.vwap > 0) {
				bandsData.push({
					time: bar.time,
					vwap: bar.vwap,
					inner_upper: bar.innerUpperBand,
					inner_lower: bar.innerLowerBand,
					outer_upper: bar.upperBand,
					outer_lower: bar.lowerBand
				});
			}
		}

		if (bandsData.length === 0) return;

		// Create mapper functions for DeviationBands
		const xMapper = (time) => {
			// Find the index for this timestamp
			for (let i = 0; i < visible.data.length; i++) {
				if (visible.data[i].time === time) {
					const dataIndex = visible.fromIndex + i;
					return this.timeScale.indexToX(dataIndex);
				}
			}
			return null;
		};

		const yMapper = (value) => {
			return panel.y + this.priceScale.priceToY(value);
		};

		// Render the bands
		this.bandsRenderer.render(ctx, bandsData, xMapper, yMapper);
	}

	/**
	 * Render candlesticks
	 */
	renderCandles(ctx, visible, panel) {
		const barWidth = this.timeScale.getBarWidth();
		const barSpacing = this.timeScale.barSpacing || 0.5;
		const effectiveBarWidth = Math.max(1, barWidth - barSpacing);
		const wickWidth = Math.max(1, effectiveBarWidth * 0.1);

		// Debug log first few renders
		if (this.renderCount === undefined) this.renderCount = 0;
		if (this.renderCount < 3) {
			debug(
				`[Render ${this.renderCount}] Rendering ${visible.data.length} candles, barWidth: ${barWidth.toFixed(2)}, effectiveBarWidth: ${effectiveBarWidth.toFixed(2)}, fromIndex: ${visible.fromIndex}, toIndex: ${visible.toIndex}`
			);
			this.renderCount++;
		}

		// Iterate through visible data
		for (let i = 0; i < visible.data.length; i++) {
			const bar = visible.data[i];
			const dataIndex = visible.fromIndex + i;

			// Get X position for this bar - this should be the center of where the candle goes
			const x = this.timeScale.indexToX(dataIndex);
			if (x < -effectiveBarWidth || x > this.width) continue; // Skip off-screen bars

			// Get Y positions
			const yOpen = panel.y + this.priceScale.priceToY(bar.open);
			const yHigh = panel.y + this.priceScale.priceToY(bar.high);
			const yLow = panel.y + this.priceScale.priceToY(bar.low);
			const yClose = panel.y + this.priceScale.priceToY(bar.close);

			// Neutral candle colors preserve direction without introducing red/green emotional bias.
			const isPlaceholder =
				bar.isPlaceholder || (bar.volume === 0 && bar.open === bar.close && bar.high === bar.low);
			const candleColor = bar.close >= bar.open ? '#d1d5db' : '#6b7280';
			const wickColor = bar.close >= bar.open ? '#aeb4bc' : '#59616c';

			// For placeholder candles, just draw a thin line at the close price
			if (isPlaceholder) {
				ctx.strokeStyle = '#333333';
				ctx.lineWidth = 1;
				ctx.beginPath();
				ctx.moveTo(x - effectiveBarWidth / 2, yClose);
				ctx.lineTo(x + effectiveBarWidth / 2, yClose);
				ctx.stroke();
			} else {
				// Draw normal candle
				// Draw wick
				ctx.strokeStyle = wickColor;
				ctx.lineWidth = wickWidth;
				ctx.beginPath();
				ctx.moveTo(x, yHigh);
				ctx.lineTo(x, yLow);
				ctx.stroke();

				// Draw body
				const bodyTop = Math.min(yOpen, yClose);
				const bodyHeight = Math.max(1, Math.abs(yClose - yOpen));

				ctx.fillStyle = candleColor;
				ctx.fillRect(x - effectiveBarWidth / 2, bodyTop, effectiveBarWidth, bodyHeight);

				// Draw body border for better visibility
				if (effectiveBarWidth > 2) {
					ctx.strokeStyle = candleColor;
					ctx.lineWidth = 1;
					ctx.strokeRect(x - effectiveBarWidth / 2, bodyTop, effectiveBarWidth, bodyHeight);
				}
			}
		}
	}

	/**
	 * Render price axis (Y-axis)
	 */
	renderPriceAxis(ctx, panel) {
		// Background
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(this.width - this.rightMargin, panel.y, this.rightMargin, panel.height);

		// Get current price for highlight
		const lastBar = this.dataSeries.getLastBar();
		const currentPrice = lastBar?.close;

		// Set Y-axis range and render
		this.yAxis.updateRange(this.priceScale.minPrice, this.priceScale.maxPrice);
		if (currentPrice) {
			this.yAxis.setCurrentValue(currentPrice);
		}

		this.yAxis.render(ctx, this.width - this.rightMargin, panel.y, this.rightMargin, panel.height, {
			showGrid: true,
			gridWidth: this.width - this.rightMargin,
			showCurrentValue: true,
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

		// Render indicator
		indicator.render(ctx, 0, panel.y, this.width, panel.height);
		this.renderIndicatorLabel(ctx, panel, INDICATOR_LABELS[indicatorName]);

		// Panel separator
		this.renderPanelSeparator(ctx, panel.y + panel.height);
	}

	/**
	 * Render a quiet, persistent pane title above the indicator artwork.
	 */
	renderIndicatorLabel(ctx, panel, label) {
		if (!label) return;

		ctx.save();
		ctx.font = '500 11px Inter, ui-sans-serif, system-ui, sans-serif';
		const y = panel.y + 5;
		const horizontalPadding = 5;
		const labelHeight = 19;
		const labelWidth = Math.ceil(ctx.measureText(label).width) + horizontalPadding * 2;
		const plotRight = this.width - this.rightMargin;
		const x = Math.max(8, plotRight - labelWidth - 8);

		ctx.fillStyle = 'rgba(8, 10, 13, 0.82)';
		ctx.beginPath();
		ctx.roundRect(x, y, labelWidth, labelHeight, 3);
		ctx.fill();

		ctx.fillStyle = 'rgba(226, 232, 240, 0.78)';
		ctx.textAlign = 'left';
		ctx.textBaseline = 'top';
		ctx.fillText(label, x + horizontalPadding, y + 3);
		ctx.restore();
	}

	/**
	 * Render panel separator line
	 */
	renderPanelSeparator(ctx, y) {
		ctx.strokeStyle = 'rgba(148, 163, 184, 0.34)';
		ctx.lineWidth = 1;
		ctx.beginPath();
		ctx.moveTo(0, y);
		ctx.lineTo(this.width, y);
		ctx.stroke();
	}

	/**
	 * Handle resize
	 */
	resize(width, height) {
		this.width = width;
		this.height = height;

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
		this.independentVwapRenderer = null;
		this.volumeProfileRenderer = null;
		this.usSessionRangeRenderer = null;

		// Destroy indicators
		for (const indicator of Object.values(this.indicators)) {
			if (indicator.destroy) indicator.destroy();
		}
		this.indicators = null;
	}
}
