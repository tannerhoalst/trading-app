// Chart.js
import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		this.data = (config.data || []).sort((a, b) => a.time - b.time);
		this.candleOptions = config.candleOptions || {};
		this.rightMargin = config.rightMargin || 40;
		this.dpr = window.devicePixelRatio || 1;

		// Extra padding (in pixels) to prevent clipping at the top and bottom.
		this.padding = 5;

		this.candleRenderer = new Candlestick(this.candleOptions);

		// Instantiate deviation bands.
		this.deviationBands = new DeviationBands({
			multiplier: 2.5,
			lineColor: '#FF0000',
			lineWidth: 1
		});

		// Create scaling engine if there is data.
		if (this.data.length) {
			const { fullMinPrice, fullMaxPrice } = this.calculateFullPriceRange(this.data);
			this.scalingEngine = new ScalingEngine({
				startTime: this.data[0].time,
				endTime: this.data[this.data.length - 1].time,
				minPrice: fullMinPrice,
				maxPrice: fullMaxPrice,
				width: 0, // will be updated in updateDimensions()
				height: 0,
				rightMargin: this.rightMargin
			});
		}

		// Pan offsets.
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// Create an offscreen canvas to cache the rendered pixel map.
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');

		// Full chart dimensions (in CSS pixels) will be determined when dimensions are updated.
		this.width = 0;
		this.height = 0;
	}

	/**
	 * Calculates the full price range by including both candlestick values and deviation bands.
	 */
	calculateFullPriceRange(data) {
		const candleLows = data.map((bar) => bar.low);
		const candleHighs = data.map((bar) => bar.high);

		// Get deviation band values from the calculated bands.
		const bands = this.deviationBands.calculate(data);
		const deviationLows = bands ? bands.map((b) => b.outerLower) : [];
		const deviationHighs = bands ? bands.map((b) => b.outerUpper) : [];

		const fullMinPrice = Math.min(...candleLows, ...deviationLows);
		const fullMaxPrice = Math.max(...candleHighs, ...deviationHighs);

		return { fullMinPrice, fullMaxPrice };
	}

	updateDimensions(visibleWidth, visibleHeight) {
		this.height = visibleHeight;
		this.width = visibleWidth; // visible area width

		// Update scaling engine dimensions if it exists.
		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(visibleWidth, visibleHeight);
		}

		// Calculate the full width needed for all candles.
		const defaultCandleWidth = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const totalChartWidth = this.data.length * (defaultCandleWidth + gap);

		// Set offscreen canvas to full chart dimensions (in physical pixels),
		// adding extra padding at the top and bottom.
		this.offscreenCanvas.width = totalChartWidth * this.dpr;
		this.offscreenCanvas.height = (this.height + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		// Rebuild the cached pixel map.
		this.updatePixelMap();
	}

	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		if (this.data.length) {
			const { fullMinPrice, fullMaxPrice } = this.calculateFullPriceRange(this.data);
			if (this.scalingEngine) {
				this.scalingEngine.updatePriceRange(fullMinPrice, fullMaxPrice);
			} else {
				this.scalingEngine = new ScalingEngine({
					startTime: this.data[0].time,
					endTime: this.data[this.data.length - 1].time,
					minPrice: fullMinPrice,
					maxPrice: fullMaxPrice,
					width: this.width || 0,
					height: this.height || 0,
					rightMargin: this.rightMargin
				});
			}
		}
		// Rebuild pixel map when data updates.
		this.updatePixelMap();
	}

	/**
	 * updatePixelMap pre-renders the entire chart (candles and deviation bands)
	 * onto the offscreen canvas. It uses the full chart width.
	 */
	updatePixelMap() {
		// Ensure we have data, height, and a scaling engine.
		if (!this.data.length || !this.height || !this.scalingEngine) return;

		const defaultCandleWidth = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const totalChartWidth = this.data.length * (defaultCandleWidth + gap);

		// Clear the entire offscreen canvas including extra padding.
		this.offscreenCtx.clearRect(0, 0, totalChartWidth, this.height + 2 * this.padding);

		// Render candlesticks.
		// Offset y coordinates by the top padding.
		const yMapper = (price) => this.scalingEngine.priceToY(price) + this.padding;

		for (let i = 0; i < this.data.length; i++) {
			const bar = this.data[i];
			const xCenter = i * (defaultCandleWidth + gap) + defaultCandleWidth / 2;
			this.candleRenderer.render(this.offscreenCtx, xCenter, bar, yMapper, defaultCandleWidth);
		}

		// Mapping functions for deviation bands.
		const xMapper = (time) => {
			const index = this.data.findIndex((bar) => bar.time === time);
			return index === -1 ? 0 : index * (defaultCandleWidth + gap) + defaultCandleWidth / 2;
		};

		this.deviationBands.render(this.offscreenCtx, this.data, xMapper, yMapper);
	}

	/**
	 * render draws the visible portion of the offscreen canvas onto the main canvas.
	 * It uses drawImage with source cropping so that panning reveals different parts of the chart.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The main canvas context.
	 * @param {number} x - The x position where the chart section begins.
	 * @param {number} y - The y position where the chart section begins.
	 * @param {number} panelWidth - The visible width of the chart section.
	 * @param {number} panelHeight - The visible height of the chart section.
	 */
	render(ctx, x, y, panelWidth, panelHeight) {
		console.log('rendering chart.js');
		if (!this.data.length) return;

		// The offscreen canvas covers the full chart width and has extra vertical padding.
		// Adjust the source y coordinate to account for the top padding.
		const sx = -this.panTimeOffset;
		const sy = this.padding - this.panPriceOffset;

		// Multiply source coordinates and dimensions by dpr so that we extract the correct region.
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
