// Chart.js
import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		// -- force 1px-wide candles with no overlap --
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
		this.padding = 5;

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
		const totalChartW = this.maxDataPoints * (w + gap);

		this.offscreenCanvas.width = totalChartW * this.dpr;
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
		// how many device pixels each column occupies
		const deviceCol = (w + gap) * this.dpr;

		this.offscreenCtx.clearRect(0, 0, this.offscreenCanvas.width, this.offscreenCanvas.height);

		// snap Y to device pixels
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};

		ordered.forEach((entry, i) => {
			const bar = entry.candle;

			// 1) compute left-edge in device px and snap to integer
			const xLeftDevice = Math.round(i * deviceCol);
			const xLeft = xLeftDevice / this.dpr;

			// 2) center for the wick: left + w/2 (for w=1, this is half-px)
			const xCenter = xLeft + w / 2;

			this.candleRenderer.render(this.offscreenCtx, xCenter, bar, yMapper, w);
		});

		// draw deviation bands (snapping X similarly)
		const bandData = ordered.map((e) => e.bands).filter(Boolean);
		const xMapper = (time) => {
			const idx = ordered.findIndex((e) => e.candle.time === time);
			if (idx < 0) return 0;
			const xLeftDevice = Math.round(idx * deviceCol);
			return xLeftDevice / this.dpr + w / 2;
		};
		this.deviationBands.render(this.offscreenCtx, bandData, xMapper, yMapper);
	}

	updatePixelMapNewCandle(candle, bands) {
		const w = this.candleOptions.width;
		const gap = this.candleOptions.gap;
		const deviceCol = (w + gap) * this.dpr;
		const slotW = deviceCol;
		const fullW = this.offscreenCanvas.width;
		const fullH = this.offscreenCanvas.height;

		// shift left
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
		// clear trailing column
		this.offscreenCtx.clearRect(fullW - slotW, 0, slotW, fullH);

		// draw new candle at the far right
		const xLeftDevice = (this.maxDataPoints - 1) * deviceCol;
		const xLeft = xLeftDevice / this.dpr;
		const xCenter = xLeft + w / 2;
		const yMapper = (price) => {
			const raw = this.scalingEngine.priceToY(price) + this.padding;
			return Math.round(raw * this.dpr) / this.dpr;
		};

		this.candleRenderer.render(this.offscreenCtx, xCenter, candle, yMapper, w);

		// redraw bands
		this.updatePixelMapFull();
	}

	newCandle(candle, bands) {
		this.pushData(candle, bands);

		if (!this.initializedRange) {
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
			let { minPrice, maxPrice } = this.scalingEngine;
			if (candle.low < minPrice) minPrice = candle.low;
			if (candle.high > maxPrice) maxPrice = candle.high;
			if (
				this.scalingEngine.updatePriceRange &&
				(minPrice !== this.scalingEngine.minPrice || maxPrice !== this.scalingEngine.maxPrice)
			) {
				this.scalingEngine.updatePriceRange(minPrice, maxPrice);
			}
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
