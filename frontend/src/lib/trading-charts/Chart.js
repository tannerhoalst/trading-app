import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		// circular buffer setup
		this.maxDataPoints = config.maxDataPoints || 10080;
		this.data = new Array(this.maxDataPoints);
		this.head = 0;
		this.size = 0;

		// chart options
		this.candleOptions = config.candleOptions || {};
		this.rightMargin = config.rightMargin || 40;
		this.dpr = window.devicePixelRatio || 1;
		this.padding = 5;

		this.candleRenderer = new Candlestick(this.candleOptions);
		this.deviationBands = new DeviationBands({
			lineColor: config.bandsLineColor,
			lineWidth: config.bandsLineWidth
		});

		// pan offsets
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// offscreen canvas
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		this.width = 0;
		this.height = 0;

		// price range initialization flag
		this.initializedRange = false;
	}

	// Buffer helpers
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

	// Resize & dimensions
	updateDimensions(visibleWidth, visibleHeight) {
		this.width = visibleWidth;
		this.height = visibleHeight;

		const w = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const totalChartWidth = this.maxDataPoints * (w + gap);

		this.offscreenCanvas.width = totalChartWidth * this.dpr;
		this.offscreenCanvas.height = (this.height + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		// update scaling engine size if exists
		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(visibleWidth, visibleHeight);
		}

		// redraw if data exists
		if (this.size > 0 && this.initializedRange) {
			this.updatePixelMapFull();
		}
	}

	// Full-chart rendering
	updatePixelMapFull() {
		if (this.size === 0 || !this.scalingEngine) return;

		const ordered = this.getOrderedData();
		const w = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;

		this.offscreenCtx.clearRect(0, 0, this.offscreenCanvas.width, this.offscreenCanvas.height);

		const yMapper = (price) => this.scalingEngine.priceToY(price) + this.padding;

		// draw candles
		ordered.forEach((entry, i) => {
			const bar = entry.candle;
			const xCenter = i * (w + gap) + w / 2;
			this.candleRenderer.render(this.offscreenCtx, xCenter, bar, yMapper, w);
		});

		// draw deviation bands
		const bandData = ordered.map((e) => e.bands).filter((b) => b);
		const xMapper = (time) => {
			const idx = ordered.findIndex((e) => e.candle.time === time);
			return idx === -1 ? 0 : idx * (w + gap) + w / 2;
		};
		this.deviationBands.render(this.offscreenCtx, bandData, xMapper, yMapper);
	}

	// Incremental update
	updatePixelMapNewCandle(candle, bands) {
		const w = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const slotW = (w + gap) * this.dpr;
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

		// clear trailing slot
		this.offscreenCtx.clearRect(fullW - slotW, 0, slotW, fullH);

		// draw new candle
		const yMapper = (price) => this.scalingEngine.priceToY(price) + this.padding;
		const xCenter = (this.maxDataPoints - 1) * (w + gap) + w / 2;
		this.candleRenderer.render(this.offscreenCtx, xCenter, candle, yMapper, w);

		// redraw bands
		this.updatePixelMapFull();
	}

	// Public API: add a new candle
	newCandle(candle, bands) {
		console.log('new candle called');
		this.pushData(candle, bands);

		// initialize price range off the first candle
		if (!this.initializedRange) {
			const open = candle.open;
			const buffer = open * 0.01;
			const minPrice = open - buffer;
			const maxPrice = open + buffer;
			this.scalingEngine = new ScalingEngine({
				startTime: candle.time,
				endTime: candle.time,
				minPrice,
				maxPrice,
				width: this.width,
				height: this.height,
				rightMargin: this.rightMargin
			});
			this.initializedRange = true;
		} else {
			// update time range
			const ord = this.getOrderedData();
			if (this.scalingEngine.updateTimeRange) {
				this.scalingEngine.updateTimeRange(ord[0].candle.time, ord[ord.length - 1].candle.time);
			}
			// expand price range if new extremes
			const high = candle.high;
			const low = candle.low;
			let newMin = this.scalingEngine.minPrice;
			let newMax = this.scalingEngine.maxPrice;
			if (low < newMin) newMin = low;
			if (high > newMax) newMax = high;
			if (
				(newMin !== this.scalingEngine.minPrice || newMax !== this.scalingEngine.maxPrice) &&
				this.scalingEngine.updatePriceRange
			) {
				this.scalingEngine.updatePriceRange(newMin, newMax);
			}
		}

		// render
		if (this.size < this.maxDataPoints) {
			this.updatePixelMapFull();
		} else {
			this.updatePixelMapNewCandle(candle, bands);
		}
	}

	// Update latest candle
	updateCandle(candle, bands) {
		if (!this.initializedRange) return;

		const lastIdx =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIdx] = { candle, bands };

		// clear and redraw full
		this.updatePixelMapFull();
	}

	// Blit to screen
	render(ctx, x, y, panelWidth, panelHeight) {
		if (!this.initializedRange) return;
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
