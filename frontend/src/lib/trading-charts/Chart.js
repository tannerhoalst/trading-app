// src/web/ui/Chart.js
import { Candlestick } from './Candlestick.js';
import { ScalingEngine } from './ScalingEngine.js';
import { DeviationBands } from './DeviationBands.js';
import { YAxis } from './YAxis.js';

// Constants for magic numbers
const PRICE_BUFFER_PERCENT = 0.02;
const PRICE_PADDING_PERCENT = 0.05;

export class Chart {
	constructor(config = {}) {
		// Use the candleOptions passed in, with defaults if not provided
		config.candleOptions = config.candleOptions || {};
		if (config.candleOptions.width === undefined) {
			config.candleOptions.width = 1 / (window.devicePixelRatio || 1);
		}
		if (config.candleOptions.gap === undefined) {
			config.candleOptions.gap = 0;
		}

		this.maxDataPoints = config.maxDataPoints || 10080;
		this.data = new Array(this.maxDataPoints);
		this.head = 0;
		this.size = 0;

		this.candleOptions = config.candleOptions;
		this.rightMargin = config.rightMargin || 80; // Increased for better label visibility
		this.dpr = window.devicePixelRatio || 1;
		this.padding = 5; // top+bottom

		this.candleRenderer = new Candlestick(this.candleOptions);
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
		const initialWidth = Math.max(1920, this.maxDataPoints * (this.candleOptions.width + this.candleOptions.gap));
		this.offscreenCanvas.width = initialWidth * this.dpr;
		this.offscreenCanvas.height = 500 * this.dpr; // Default height
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
		this.initializedRange = false;
	}

	// push one more candle+bands into the circular buffer
	pushData(candle, bands) {
		this.data[this.head] = { candle, bands };
		this.head = (this.head + 1) % this.maxDataPoints;
		if (this.size < this.maxDataPoints) this.size++;
		
	}

	getIndex(i) {
		return (this.head - this.size + i + this.maxDataPoints) % this.maxDataPoints;
	}
	
	getData(i) {
		if (i < 0 || i >= this.size) return null;
		return this.data[this.getIndex(i)];
	}

	getOrderedData() {
		const out = [];
		for (let i = 0; i < this.size; i++) {
			out.push(this.data[this.getIndex(i)]);
		}
		return out;
	}

	updateDimensions(visibleWidth, visibleHeight) {
		this.width = visibleWidth;
		this.height = visibleHeight;

		const w = this.candleOptions.width;
		const gap = this.candleOptions.gap;
		
		// Ensure we have enough width to cover the full canvas plus margin
		// We multiply by at least 2 to ensure we have enough for panning
		const totalW = Math.max(visibleWidth * 2, this.maxDataPoints * (w + gap));

		this.offscreenCanvas.width = totalW * this.dpr;
		this.offscreenCanvas.height = (this.height + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(visibleWidth, visibleHeight);
		}
		if (this.size > 0 && this.initializedRange) {
			this.updatePixelMapFull();
		}
	}

	updatePixelMapFull() {
		if (this.size === 0 || !this.scalingEngine) return;

		const ordered = this.getOrderedData();
		const w = this.candleOptions.width;
		const gap = this.candleOptions.gap;
		const deviceCol = (w + gap) * this.dpr;

		// clear
		this.offscreenCtx.clearRect(0, 0, this.offscreenCanvas.width, this.offscreenCanvas.height);

		// y‐mapper uses the shared scalingEngine
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};

		// draw candles
		ordered.forEach((entry, i) => {
			const bar = entry.candle;
			const xLeftDevice = Math.round(i * deviceCol);
			const xCenter = xLeftDevice / this.dpr + w / 2;
			this.candleRenderer.render(this.offscreenCtx, xCenter, bar, yMapper, w);
		});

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

		// x‐mapper: map each band‐point's time back to its candle index
		const xMapper = (time) => {
			const idx = ordered.findIndex((e) => e.candle.time === time);
			if (idx < 0) return 0;
			const xLeftDevice = Math.round(idx * deviceCol);
			return xLeftDevice / this.dpr + w / 2;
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
		const w = this.candleOptions.width;
		const gap = this.candleOptions.gap;
		const deviceCol = (w + gap) * this.dpr;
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

		if (this.size < this.maxDataPoints) {
			this.updatePixelMapFull();
		} else {
			this.updatePixelMapNewCandle(candle, bands);
		}
	}

	updateCandle(candle, bands) {
		if (!this.initializedRange) return;
		const lastIdx =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;

		this.data[lastIdx] = { candle, bands };
		
		// Optimized: only redraw the last candle instead of full redraw
		this.updateLastCandle(candle, bands);
	}
	
	/**
	 * Optimized method to only update the last candle without redrawing everything
	 */
	updateLastCandle(candle, bands) {
		if (!this.scalingEngine) return;
		
		const w = this.candleOptions.width;
		const gap = this.candleOptions.gap;
		const deviceCol = (w + gap) * this.dpr;
		
		// Calculate position of last candle
		const xLeftDevice = this.size < this.maxDataPoints
			? (this.size - 1) * deviceCol
			: (this.maxDataPoints - 1) * deviceCol;
		const xCenter = xLeftDevice / this.dpr + w / 2;
		
		// Clear only the area where the last candle is
		const clearWidth = deviceCol;
		const clearX = xLeftDevice;
		this.offscreenCtx.clearRect(clearX, 0, clearWidth, this.offscreenCanvas.height);
		
		// Create y-mapper
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};
		
		// Redraw just the last candle
		this.candleRenderer.render(this.offscreenCtx, xCenter, candle, yMapper, w);
		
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
		const lastIdx =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;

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
		this.size = 0;
		this.head = 0;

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
		if (this.size === 0 || !this.scalingEngine) {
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
		if (this.size > 0) {
			const lastData = this.getData(this.size - 1);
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
	
	// Clean up resources
	dispose() {
		// Clear offscreen canvas
		if (this.offscreenCanvas) {
			this.offscreenCanvas.width = 0;
			this.offscreenCanvas.height = 0;
			this.offscreenCanvas = null;
			this.offscreenCtx = null;
		}
		
		// Clear data
		this.data = [];
		this.size = 0;
		this.head = 0;
		
		// Clear references
		this.candleRenderer = null;
		this.deviationBands = null;
		this.scalingEngine = null;
	}
}
