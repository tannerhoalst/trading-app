// Chart.js
import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';

export class Chart {
	/**
	 * @param {Object} config - Configuration options.
	 * @param {Array} config.data - Array of candlestick data objects.
	 * @param {Object} config.candleOptions - Options for candlestick styling.
	 * @param {number} [config.rightMargin=40] - Space reserved on the right for the price axis.
	 */
	constructor(config = {}) {
		this.data = (config.data || []).sort((a, b) => a.time - b.time);
		this.candleOptions = config.candleOptions || {};
		this.rightMargin = config.rightMargin || 40;

		// Instantiate the candlestick renderer.
		this.candleRenderer = new Candlestick(this.candleOptions);

		// Create the scaling engine if there is data.
		if (this.data.length) {
			let fullMinPrice = Math.min(...this.data.map((bar) => bar.low));
			let fullMaxPrice = Math.max(...this.data.map((bar) => bar.high));
			this.scalingEngine = new ScalingEngine({
				startTime: this.data[0].time,
				endTime: this.data[this.data.length - 1].time,
				minPrice: fullMinPrice,
				maxPrice: fullMaxPrice,
				width: 0, // will be updated when dimensions are known
				height: 0, // will be updated when dimensions are known
				rightMargin: this.rightMargin
			});
		}

		// Pan offsets (can be updated externally).
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;
	}

	/**
	 * Updates the dimensions of the chart and its scaling engine.
	 * @param {number} width - New width for the price panel.
	 * @param {number} height - New height for the price panel.
	 */
	updateDimensions(width, height) {
		this.width = width;
		this.height = height;
		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(width, height);
		}
	}

	/**
	 * Updates the candlestick data and recalculates the scaling range.
	 * @param {Array} data - New candlestick data objects.
	 */
	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		if (this.data.length) {
			let fullMinPrice = Math.min(...this.data.map((bar) => bar.low));
			let fullMaxPrice = Math.max(...this.data.map((bar) => bar.high));
			if (this.scalingEngine) {
				this.scalingEngine.updatePriceRange(fullMinPrice, fullMaxPrice);
			} else {
				// Create a new scaling engine if one doesn't exist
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
	}

	/**
	 * Renders the price candlestick chart in the specified panel.
	 * @param {CanvasRenderingContext2D} ctx - The canvas 2D context.
	 * @param {number} x - The x-coordinate of the panel’s top-left corner.
	 * @param {number} y - The y-coordinate of the panel’s top-left corner.
	 * @param {number} panelWidth - Width of the panel.
	 * @param {number} panelHeight - Height of the panel.
	 */
	render(ctx, x, y, panelWidth, panelHeight) {
		console.log('Chart.js render function called');
		if (!this.data.length) return;
		const defaultCandleWidth = this.candleRenderer.options.width;
		const gapPhysical = this.candleRenderer.options.gap || 0;
		// Here we assume DPI conversion is handled by Canvas.js.
		const gap = gapPhysical;

		for (let i = 0; i < this.data.length; i++) {
			const bar = this.data[i];
			const xCenter =
				x + i * (defaultCandleWidth + gap) + defaultCandleWidth / 2 + this.panTimeOffset;
			// Use the scaling engine to map price values.
			const yMapper = (price) => this.scalingEngine.priceToY(price);
			this.candleRenderer.render(
				ctx,
				xCenter,
				bar,
				(price) => y + yMapper(price) + this.panPriceOffset,
				defaultCandleWidth
			);
		}
	}
}
