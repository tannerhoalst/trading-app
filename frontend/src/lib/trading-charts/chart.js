// Chart.js
import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		this.data = (config.data || []).sort((a, b) => a.time - b.time);
		this.candleOptions = config.candleOptions || {};
		this.rightMargin = config.rightMargin || 40;

		this.candleRenderer = new Candlestick(this.candleOptions);

		// Create scaling engine if there is data.
		if (this.data.length) {
			let fullMinPrice = Math.min(...this.data.map((bar) => bar.low));
			let fullMaxPrice = Math.max(...this.data.map((bar) => bar.high));
			this.scalingEngine = new ScalingEngine({
				startTime: this.data[0].time,
				endTime: this.data[this.data.length - 1].time,
				minPrice: fullMinPrice,
				maxPrice: fullMaxPrice,
				width: 0,
				height: 0,
				rightMargin: this.rightMargin
			});
		}

		// Pan offsets.
		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		// Instantiate deviation bands (customize options as needed).
		this.deviationBands = new DeviationBands({
			multiplier: 2.5,
			lineColor: '#FF0000',
			lineWidth: 1
		});
	}

	updateDimensions(width, height) {
		this.width = width;
		this.height = height;
		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(width, height);
		}
	}

	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		if (this.data.length) {
			let fullMinPrice = Math.min(...this.data.map((bar) => bar.low));
			let fullMaxPrice = Math.max(...this.data.map((bar) => bar.high));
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
	}

	render(ctx, x, y, panelWidth, panelHeight) {
		console.log('Chart.js render function called');
		if (!this.data.length) return;

		const defaultCandleWidth = this.candleRenderer.options.width;
		const gapPhysical = this.candleRenderer.options.gap || 0;
		const gap = gapPhysical;

		// Render candlesticks.
		for (let i = 0; i < this.data.length; i++) {
			const bar = this.data[i];
			const xCenter =
				x + i * (defaultCandleWidth + gap) + defaultCandleWidth / 2 + this.panTimeOffset;
			const yMapper = (price) => this.scalingEngine.priceToY(price);
			this.candleRenderer.render(
				ctx,
				xCenter,
				bar,
				(price) => y + yMapper(price) + this.panPriceOffset,
				defaultCandleWidth
			);
		}

		// Define mapping functions for deviation bands.
		const xMapper = (time) => {
			// Use the same logic as candlestick x positioning.
			const index = this.data.findIndex((bar) => bar.time === time);
			if (index === -1) return x;
			return x + index * (defaultCandleWidth + gap) + defaultCandleWidth / 2 + this.panTimeOffset;
		};
		const yMapper = (price) => {
			return y + this.scalingEngine.priceToY(price) + this.panPriceOffset;
		};

		// Render deviation bands on the same canvas.
		this.deviationBands.render(ctx, this.data, xMapper, yMapper);
	}
}
