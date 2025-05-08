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
		const totalW = this.maxDataPoints * (w + gap);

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

		// x‐mapper: map each band‐point’s time back to its candle index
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
			const buffer = open * 0.01;
			this.scalingEngine = new ScalingEngine({
				startTime: candle.time,
				endTime: candle.time,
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

			if (bands && bands.length) {
				bands.forEach((b) => {
					min = Math.min(min, b.vwap, b.inner_lower, b.outer_lower);
					max = Math.max(max, b.vwap, b.inner_upper, b.outer_upper);
				});
			}
		});

		if (min === Infinity || max === -Infinity) {
			return { min: 0, max: 1 };
		}
		return { min, max };
	}

	render(ctx, x, y, panelWidth, panelHeight) {
		if (!this.initializedRange) return;

		ctx.imageSmoothingEnabled = false;
		ctx.canvas.style.imageRendering = 'pixelated';

		const sx = -this.panTimeOffset;
		const sy = this.padding - this.panPriceOffset;

		ctx.drawImage(
			this.offscreenCanvas,
			sx * this.dpr,
			sy * this.dpr,
			panelWidth * this.dpr,
			panelHeight * this.dpr,
			x,
			y,
			panelWidth,
			panelHeight
		);
	}
}
