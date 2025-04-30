// src/lib/trading-charts/Chart.js

import { Candlestick } from './candlestick.js';
import { ScalingEngine } from './scaling_engine.js';
import { DeviationBands } from './DeviationBands.js';

export class Chart {
	constructor(config = {}) {
		this.data = (config.data || []).sort((a, b) => a.time - b.time);
		this.candleOptions = config.candleOptions || {};
		this.rightMargin = config.rightMargin || 40;
		this.dpr = window.devicePixelRatio || 1;

		this.padding = 5;
		this.candleRenderer = new Candlestick(this.candleOptions);
		this.deviationBands = new DeviationBands({
			multiplier: 2.5,
			lineColor: '#3B3B3B',
			lineWidth: 1
		});

		if (this.data.length) {
			const { fullMinPrice, fullMaxPrice } = this.calculateFullPriceRange(this.data);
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

		this.panTimeOffset = 0;
		this.panPriceOffset = 0;

		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		this.width = 0;
		this.height = 0;
	}

	calculateFullPriceRange(data) {
		const candleLows = data.map((bar) => bar.low);
		const candleHighs = data.map((bar) => bar.high);
		const bands = this.deviationBands.calculate(data) || [];
		const deviationLows = bands.map((b) => b.outerLower);
		const deviationHighs = bands.map((b) => b.outerUpper);

		const fullMinPrice = Math.min(...candleLows, ...deviationLows);
		const fullMaxPrice = Math.max(...candleHighs, ...deviationHighs);
		return { fullMinPrice, fullMaxPrice };
	}

	updateDimensions(visibleWidth, visibleHeight) {
		this.height = visibleHeight;
		this.width = visibleWidth;

		if (this.scalingEngine) {
			this.scalingEngine.updateDimensions(visibleWidth, visibleHeight);
		}

		const defaultCandleWidth = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const totalChartWidth = this.data.length * (defaultCandleWidth + gap);

		this.offscreenCanvas.width = totalChartWidth * this.dpr;
		this.offscreenCanvas.height = (this.height + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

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
					width: this.width,
					height: this.height,
					rightMargin: this.rightMargin
				});
			}
		}

		this.updatePixelMap();
	}

	updatePixelMap() {
		if (!this.data.length || !this.height || !this.scalingEngine) return;

		const w = this.candleRenderer.options.width;
		const gap = this.candleRenderer.options.gap || 0;
		const totalChartWidth = this.data.length * (w + gap);

		this.offscreenCtx.clearRect(0, 0, totalChartWidth, this.height + 2 * this.padding);
		const yMapper = (price) => this.scalingEngine.priceToY(price) + this.padding;

		for (let i = 0; i < this.data.length; i++) {
			const bar = this.data[i];
			const xCenter = i * (w + gap) + w / 2;
			this.candleRenderer.render(this.offscreenCtx, xCenter, bar, yMapper, w);
		}

		const xMapper = (time) => {
			const idx = this.data.findIndex((b) => b.time === time);
			return idx === -1 ? 0 : idx * (w + gap) + w / 2;
		};
		this.deviationBands.render(this.offscreenCtx, this.data, xMapper, yMapper);
	}

	render(ctx, x, y, panelWidth, panelHeight) {
		if (!this.data.length) return;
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

	// ←—————— NEW METHODS ——————→

	/**
	 * Called by ChartCanvas for a brand-new candle (new timestamp).
	 */
	newCandle(candle) {
		this.data.push(candle);
		// (optional) update your scalingEngine’s time range if supported:
		if (this.scalingEngine?.updateTimeRange) {
			this.scalingEngine.updateTimeRange(this.data[0].time, this.data[this.data.length - 1].time);
		}
		this.updateData(this.data);
	}

	/**
	 * Called by ChartCanvas when the most-recent candle simply updates.
	 */
	updateCandle(candle) {
		if (!this.data.length) return;
		this.data[this.data.length - 1] = candle;
		this.updateData(this.data);
	}
}
