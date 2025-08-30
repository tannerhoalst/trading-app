// src/web/ui/Chart.js
import { Candlestick } from './Candlestick.js';
import { ScalingEngine } from './ScalingEngine.js';
import { DeviationBands } from './DeviationBands.js';
import { YAxis } from './YAxis.js';
import { TimeScale } from './TimeScale.js';

// Constants for magic numbers
const PRICE_BUFFER_PERCENT = 0.02;
const PRICE_PADDING_PERCENT = 0.05;

export class Chart {
	constructor(config = {}) {
		// Store DPR early and consistently
		this.dpr = window.devicePixelRatio || 1;
		
		this.maxDataPoints = config.maxDataPoints || 10080;
		this.data = [];

		this.rightMargin = config.rightMargin || 80; // Increased for better label visibility
		this.padding = 5; // top+bottom
		
		// Create TimeScale for coordinate mapping
		this.timeScale = config.timeScale || new TimeScale({
			width: 0, // Will be set in updateDimensions
			rightMargin: this.rightMargin,
			defaultVisibleBars: config.defaultVisibleBars || 200
		});
		this.timeScale.setData(this.data);

		// Professional candlestick renderer with configurable styles
		this.candleRenderer = new Candlestick({
			style: config.candleStyle || 'candles',  // 'candles', 'hollow', 'bars', 'line'
			upColor: config.candleUpColor || '#26a69a',
			downColor: config.candleDownColor || '#ef5350',
			wickUpColor: config.wickUpColor || '#26a69a',
			wickDownColor: config.wickDownColor || '#ef5350',
			pixelPerfect: true,
			enableAntiAliasing: true
		});
		this.deviationBands = new DeviationBands({
			lineColor: config.bandsLineColor,
			lineWidth: config.bandsLineWidth
		});
		this.bandsEnabled = true; // Toggle for showing/hiding bands

		this.panTimeOffset = 0;
		this.panPriceOffset = 0;
		
		// Y-axis renderer
		this.yAxis = new YAxis({
			width: this.rightMargin,
			currentPriceBoxColor: '#ff4976',
			backgroundColor: '#0E1013'
		});

		// offscreen canvas for caching
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		this.offscreenCtx.imageSmoothingEnabled = false;
		this.offscreenCanvas.style.imageRendering = 'pixelated';

		// Initialize with default dimensions - will be updated in updateDimensions
		this.width = 0;
		this.height = 0;
		
		// Set initial canvas size to prevent rendering issues
		// We'll use a reasonable default that will be updated in updateDimensions
		const assumedVisibleWidth = 1920;
		this.offscreenCanvas.width = assumedVisibleWidth * 2 * this.dpr;
		this.offscreenCanvas.height = 500 * this.dpr; // Default height
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.initializedRange = false;
	}

	// push one more candle+bands into the array
	pushData(candle, bands) {
		// Ensure candle has a time property
		const dataPoint = { 
			candle, 
			bands,
			time: candle.time || candle.openTime || Date.now()
		};
		this.data.push(dataPoint);
		if (this.data.length > this.maxDataPoints) {
			this.data.shift(); // Remove oldest
		}
		// Update TimeScale with new data
		this.timeScale.setData(this.data);
	}

	getData(i) {
		if (i < 0 || i >= this.data.length) return null;
		return this.data[i];
	}

	getOrderedData() {
		return this.data.slice();
	}

	updateDimensions(visibleWidth, visibleHeight) {
		this.width = visibleWidth;
		this.height = visibleHeight;

		// Update TimeScale dimensions
		this.timeScale.updateDimensions(visibleWidth, this.rightMargin);
		
		// Calculate canvas width based on total data points and bar width
		const barTotalWidth = this.timeScale.getBarTotalWidth();
		const totalW = Math.max(visibleWidth * 2, this.data.length * barTotalWidth);

		this.offscreenCanvas.width = totalW * this.dpr;
		this.offscreenCanvas.height = (this.height + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(visibleWidth, visibleHeight);
		}
		if (this.data.length > 0 && this.initializedRange) {
			this.updatePixelMapFull();
		}
	}

	updatePixelMapFull() {
		if (this.data.length === 0 || !this.scalingEngine) return;

		const ordered = this.getOrderedData();
		const barWidth = this.timeScale.getBarWidth();

		// clear
		this.offscreenCtx.clearRect(0, 0, this.offscreenCanvas.width, this.offscreenCanvas.height);

		// y‐mapper uses the shared scalingEngine
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};

		// Get visible range for viewport culling
		const visibleRange = {
			startTime: this.timeScale.timeRange.start,
			endTime: this.timeScale.timeRange.end
		};

		// Use batch rendering with viewport culling for better performance
		const candleData = ordered.map(entry => ({
			...entry.candle,
			time: entry.time || entry.candle.time || entry.candle.openTime
		}));
		
		// Render all visible candles in batch
		this.candleRenderer.renderBatch(
			this.offscreenCtx,
			candleData,
			this.timeScale,
			yMapper,
			visibleRange
		);

		// gather all band‐points for render
		const bandPoints = [];
		ordered.forEach((entry) => {
			const b = entry.bands;
			if (b) {
				// if user passed a single point
				if (!Array.isArray(b)) bandPoints.push(b);
				else bandPoints.push(...b);
			}
		});
		if (bandPoints.length === 0) return;

		// x‐mapper: use TimeScale for time-based positioning
		const xMapper = (time) => {
			return this.timeScale.timeToX(time);
		};

		// draw VWAP & inner/outer bands (only if enabled)
		if (this.bandsEnabled) {
			this.deviationBands.render(this.offscreenCtx, bandPoints, xMapper, yMapper);
		}
	}

	setBandsEnabled(enabled) {
		this.bandsEnabled = enabled;
		// Force a full re-render
		this.updatePixelMapFull();
	}

	updatePixelMapNewCandle(candle, bands) {
		const barWidth = this.timeScale.getBarWidth();
		const barTotalWidth = this.timeScale.getBarTotalWidth();
		const deviceCol = barTotalWidth * this.dpr;
		const slotW = deviceCol;
		const fullW = this.offscreenCanvas.width;
		const fullH = this.offscreenCanvas.height;

		// shift
		this.offscreenCtx.drawImage(
			this.offscreenCanvas,
			slotW,
			0,
			fullW - slotW,
			fullH,
			0,
			0,
			fullW - slotW,
			fullH
		);
		// clear new column
		this.offscreenCtx.clearRect(fullW - slotW, 0, slotW, fullH);

		// draw latest candle
		const xLeftDevice = (this.maxDataPoints - 1) * deviceCol;
		const xCenter = xLeftDevice / this.dpr + w / 2;
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};
		this.candleRenderer.render(this.offscreenCtx, xCenter, candle, yMapper, w);

		// full redraw bands & candles
		this.updatePixelMapFull();
	}

	newCandle(candle, bands) {
		this.pushData(candle, bands);

		if (!this.initializedRange) {
			// init scale around first candle
			const open = candle.open;
			const buffer = open * PRICE_BUFFER_PERCENT; // 2% padding
			this.scalingEngine = new ScalingEngine({
				startTimeMs: candle.time,
				endTimeMs: candle.time + 3600000, // Add 1 hour forward
				minPrice: open - buffer,
				maxPrice: open + buffer,
				width: this.width,
				height: this.height,
				rightMargin: this.rightMargin
			});
			this.initializedRange = true;
		} else {
			const ord = this.getOrderedData();
			if (this.scalingEngine.updateTimeRange) {
				this.scalingEngine.updateTimeRange(ord[0].candle.time, ord[ord.length - 1].candle.time);
			}
			// recompute full Y-range (candles + bands) + 5% padding
			let { min, max } = this._getCombinedPriceRange();
			const span = max - min;
			const pad = span * PRICE_PADDING_PERCENT;
			this.scalingEngine.updatePriceRange(min - pad, max + pad);
		}

		// Always do full redraw when buffer is at capacity
		// since we're shifting data
		if (this.data.length >= this.maxDataPoints) {
			this.updatePixelMapFull();
		} else {
			this.updatePixelMapFull();
		}
	}

	updateCandle(candle, bands) {
		if (!this.initializedRange) return;
		const lastIdx = this.data.length - 1;

		this.data[lastIdx] = { 
			candle, 
			bands,
			time: candle.time || candle.openTime || Date.now()
		};
		// Update TimeScale
		this.timeScale.setData(this.data);
		
		// Optimized: only redraw the last candle instead of full redraw
		this.updateLastCandle(candle, bands);
	}
	
	/**
	 * Optimized method to only update the last candle without redrawing everything
	 */
	updateLastCandle(candle, bands) {
		if (!this.scalingEngine) return;
		
		const barWidth = this.timeScale.getBarWidth();
		const barTotalWidth = this.timeScale.getBarTotalWidth();
		const deviceCol = barTotalWidth * this.dpr;
		
		// Calculate position of last candle using TimeScale
		const xCenter = this.timeScale.indexToX(this.data.length - 1);
		if (xCenter === null) return;
		const xLeftDevice = (xCenter - barWidth / 2) * this.dpr;
		
		// Clear a slightly larger area to account for wicks and anti-aliasing
		const clearPadding = 2;
		const clearWidth = deviceCol + clearPadding * 2;
		const clearX = xLeftDevice - clearPadding;
		this.offscreenCtx.clearRect(clearX, 0, clearWidth, this.offscreenCanvas.height);
		
		// Create y-mapper with pixel-perfect rounding
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};
		
		// Redraw just the last candle with professional rendering
		const candleWithTime = {
			...candle,
			time: candle.time || candle.openTime || Date.now()
		};
		this.candleRenderer.render(this.offscreenCtx, xCenter, candleWithTime, yMapper, barWidth);
		
		// If bands are enabled and provided, redraw them for the last candle
		if (this.bandsEnabled && bands) {
			const allBands = !Array.isArray(bands) ? [bands] : bands;
			for (const band of allBands) {
				if (!band) continue;
				
				// Draw band lines for this candle position
				if (band.outer_upper !== undefined) {
					const y = yMapper(band.outer_upper);
					this.offscreenCtx.save();
					this.offscreenCtx.strokeStyle = 'rgba(128, 128, 128, 0.3)';
					this.offscreenCtx.lineWidth = 1;
					this.offscreenCtx.beginPath();
					this.offscreenCtx.moveTo(clearX / this.dpr, y);
					this.offscreenCtx.lineTo((clearX + clearWidth) / this.dpr, y);
					this.offscreenCtx.stroke();
					this.offscreenCtx.restore();
				}
				
				if (band.outer_lower !== undefined) {
					const y = yMapper(band.outer_lower);
					this.offscreenCtx.save();
					this.offscreenCtx.strokeStyle = 'rgba(128, 128, 128, 0.3)';
					this.offscreenCtx.lineWidth = 1;
					this.offscreenCtx.beginPath();
					this.offscreenCtx.moveTo(clearX / this.dpr, y);
					this.offscreenCtx.lineTo((clearX + clearWidth) / this.dpr, y);
					this.offscreenCtx.stroke();
					this.offscreenCtx.restore();
				}
			}
		}
	}

	/**
	 * Wraps single‐point or array into an array,
	 * re-computes the scale & redraws.
	 */
	newBands(bands) {
		if (!this.initializedRange) return;
		const lastIdx = this.data.length - 1;

		// normalize to array
		const arr = Array.isArray(bands) ? bands : [bands];
		this.data[lastIdx].bands = arr;

		// update scale + redraw
		let { min, max } = this._getCombinedPriceRange();
		const span = max - min;
		const pad = span * PRICE_PADDING_PERCENT;
		this.scalingEngine.updatePriceRange(min - pad, max + pad);
		this.updatePixelMapFull();
	}

	/**
	 * Walks all candles & bands to find the global min/max
	 */
	_getCombinedPriceRange() {
		const ordered = this.getOrderedData();
		let min = Infinity,
			max = -Infinity;

		ordered.forEach(({ candle, bands }) => {
			min = Math.min(min, candle.low);
			max = Math.max(max, candle.high);

			if (bands) {
				const allBands = !Array.isArray(bands) ? [bands] : bands;
				for (const b of allBands) {
					if (!b) continue;
					if (b.outer_lower) min = Math.min(min, b.outer_lower);
					if (b.outer_upper) max = Math.max(max, b.outer_upper);
				}
			}
		});

		return { min, max };
	}

	updateData(data) {
		// reset state
		this.data = [];

		// add all candles one‐by‐one
		for (const candle of data) this.newCandle(candle);
	}

	render(ctx, x, y, panelWidth, panelHeight) {
		// Always render Y-axis background first
		ctx.save();
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x + panelWidth - this.rightMargin, y, this.rightMargin, panelHeight);
		ctx.restore();
		
		// Skip chart rendering if no data
		if (this.data.length === 0 || !this.scalingEngine) {
			return;
		}

		// Apply any offsets
		const offsetX = this.panTimeOffset;

		// Draw the offscreen canvas to the main canvas
		// Calculate the source rectangle in the offscreen buffer
		const srcWidth = panelWidth * this.dpr;
		const srcHeight = (panelHeight - this.padding * 2) * this.dpr;
		const srcX = offsetX * this.dpr;
		const srcY = this.padding * this.dpr;

		// Draw at the specified position with the requested width and height
		ctx.drawImage(
			this.offscreenCanvas,
			srcX,
			srcY,
			srcWidth,
			srcHeight,
			x,
			y + this.padding,
			panelWidth,
			panelHeight - this.padding * 2
		);

		ctx.restore();
		
		// Display price axis over the Y-axis background
		this.renderPriceAxis(ctx, x + panelWidth - this.rightMargin, y, this.rightMargin, panelHeight, panelWidth - this.rightMargin);
	}

	renderPriceAxis(ctx, x, y, width, height, gridWidth) {
		// Skip if no scaling engine
		if (!this.scalingEngine) return;
		
		// Use the ScalingEngine's stored height which matches what was used for rendering
		// The ScalingEngine already knows the correct coordinate system
		const topPrice = this.scalingEngine.yToPrice(-this.padding);
		const bottomPrice = this.scalingEngine.yToPrice(this.scalingEngine.height + this.padding);
		
		// Update y-axis range with the actual visible range
		this.yAxis.updateRange(bottomPrice, topPrice);
		
		// Get current price from last candle
		if (this.data.length > 0) {
			const lastData = this.getData(this.data.length - 1);
			if (lastData && lastData.candle) {
				this.yAxis.setCurrentValue(lastData.candle.close);
			}
		}
		
		// Render the y-axis for the full panel height
		this.yAxis.render(ctx, x, y, width, height, {
			showGrid: true,
			showCurrentValue: true,
			gridWidth: gridWidth || width,
			formatOptions: { isPrice: true }
		});
	}
	
	// Set candle rendering style
	setCandleStyle(style) {
		if (this.candleRenderer) {
			this.candleRenderer.setStyle(style);
			this.updatePixelMapFull();
		}
	}
	
	// Clean up resources
	dispose() {
		// Clear offscreen canvas
		if (this.offscreenCanvas) {
			this.offscreenCanvas.width = 0;
			this.offscreenCanvas.height = 0;
			this.offscreenCanvas = null;
			this.offscreenCtx = null;
		}
		
		// Clear candle renderer cache
		if (this.candleRenderer) {
			this.candleRenderer.clearCache();
		}
		
		// Clear data
		this.data = [];
		
		// Clear references
		this.candleRenderer = null;
		this.deviationBands = null;
		this.scalingEngine = null;
	}
}
