// src/web/ui/Chart.js
import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		// 1px‐wide candles, no gap
		config.candleOptions = config.candleOptions || {};
		config.candleOptions.width = 1;
		config.candleOptions.gap = 0;

		this.maxDataPoints = config.maxDataPoints || 10080;
		this.data = new Array(this.maxDataPoints);
		this.head = 0;
		this.size = 0;

		this.candleOptions = config.candleOptions;
		this.rightMargin = config.rightMargin || 40;
		this.dpr = window.devicePixelRatio || 1;
		this.padding = 5; // top+bottom

		this.candleRenderer = new Candlestick(this.candleOptions);
		this.deviationBands = new DeviationBands({
			lineColor: config.bandsLineColor,
			lineWidth: config.bandsLineWidth
		});

		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// offscreen canvas for caching
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		this.offscreenCtx.imageSmoothingEnabled = false;
		this.offscreenCanvas.style.imageRendering = 'pixelated';

		this.width = 0;
		this.height = 0;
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

		// draw VWAP & inner/outer bands
		this.deviationBands.render(this.offscreenCtx, bandPoints, xMapper, yMapper);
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
			const buffer = open * 0.02; // 2% padding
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
			const pad = span * 0.05;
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
		this.updatePixelMapFull();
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
		const pad = span * 0.05;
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
		// Skip if no data or no scaling engine
		if (this.size === 0 || !this.scalingEngine) return;

		console.log(`DEBUG - Chart render - drawing at ${x},${y} with size ${panelWidth}x${panelHeight}`);
		console.log(`DEBUG - Chart render - offscreen canvas size: ${this.offscreenCanvas.width}x${this.offscreenCanvas.height}`);

		// Apply any offsets
		const offsetX = this.panTimeOffset;
		const offsetY = this.panPriceOffset;

		// Draw the offscreen canvas to the main canvas
		// Calculate the source rectangle in the offscreen buffer
		const srcWidth = Math.min(panelWidth * this.dpr, this.offscreenCanvas.width);
		const srcHeight = Math.min(panelHeight * this.dpr, this.offscreenCanvas.height);
		const srcX = Math.min(offsetX * this.dpr, this.offscreenCanvas.width - srcWidth);
		const srcY = this.padding * this.dpr;

		// Draw at the specified position with the requested width and height
		ctx.drawImage(
			this.offscreenCanvas,
			srcX,
			srcY,
			srcWidth,
			srcHeight,
			x,
			y,
			panelWidth,
			panelHeight
		);

		// Display price axis
		this.renderPriceAxis(ctx, x + panelWidth - this.rightMargin, y, this.rightMargin, panelHeight);
		
		// Draw a border around the chart for debugging
		ctx.strokeStyle = '#FF0000';
		ctx.lineWidth = 2;
		ctx.strokeRect(x, y, panelWidth, panelHeight);
	}

	renderPriceAxis(ctx, x, y, width, height) {
		if (!this.scalingEngine) return;

		ctx.save();
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);

		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';
		ctx.font = '12px monospace';
		ctx.fillStyle = '#fff';

		// Calculate appropriate price tick spacing based on the price range
		const priceRange = this.scalingEngine.maxPrice - this.scalingEngine.minPrice;
		const pixelsPerTick = 50; // Aim for ticks roughly every 50 pixels
		const numTicks = Math.max(3, Math.floor(height / pixelsPerTick));
		
		// Draw price ticks at regular intervals
		for (let i = 0; i <= numTicks; i++) {
			const tickY = y + (i * (height / numTicks));
			if (tickY >= y && tickY <= y + height) {
				// Convert pixel Y position to price
				const price = this.scalingEngine.yToPrice(tickY - y);
				
				// Format price based on its magnitude
				let priceText;
				if (price >= 10000) {
					priceText = price.toFixed(0);
				} else if (price >= 1000) {
					priceText = price.toFixed(1);
				} else if (price >= 100) {
					priceText = price.toFixed(2);
				} else {
					priceText = price.toFixed(3);
				}
				
				ctx.fillText(priceText, x + width - 5, tickY);

				// Horizontal tick line
				ctx.strokeStyle = '#333';
				ctx.lineWidth = 1;
				ctx.beginPath();
				ctx.moveTo(x, tickY);
				ctx.lineTo(x + 5, tickY);
				ctx.stroke();
			}
		}

		ctx.restore();
	}
}
