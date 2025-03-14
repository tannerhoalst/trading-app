// cvd.js

import { Candlestick } from './candlestick.js';
import { MovingAverage } from './MovingAverage.js';
import { StandardDeviation } from './StandardDeviation.js';

export class CVD {
	/**
	 * @param {Object} options - Configuration options for the CVD renderer.
	 * @param {number} [options.width=5] - Width of each candlestick in pixels.
	 * @param {number} [options.gap=1] - Gap in pixels between candlesticks.
	 * @param {string} [options.upColor="#4bffb5"] - Color for bullish (up) candles.
	 * @param {string} [options.downColor="#ff4976"] - Color for bearish (down) candles.
	 */
	constructor(options = {}) {
		this.options = {
			width: options.width || 5,
			gap: options.gap || 1,
			upColor: options.upColor || '#4bffb5',
			downColor: options.downColor || '#ff4976',
			...options
		};

		// Create the candlestick renderer.
		this.candleRenderer = new Candlestick({
			width: this.options.width,
			gap: this.options.gap,
			upColor: this.options.upColor,
			downColor: this.options.downColor
		});

		// Create indicator instances with default window sizes.
		// These default values can later be modified using setIndicatorOptions().
		this.movingAverage = new MovingAverage({
			windowSize: 15, // Default moving average window size.
			lineColor: 'blue',
			lineWidth: 2
		});
		this.stdDeviation = new StandardDeviation({
			windowSize: 15, // Default standard deviation window size.
			lineColor: 'red',
			lineWidth: 1
		});

		// Cache for indicator calculations.
		this._lastCvdData = null;
		this._cachedMA = null;
		this._cachedStd = null;
		this._cachedUpper = null;
		this._cachedLower = null;
	}

	/**
	 * Updates indicator options.
	 * This method allows you to change the moving average and standard deviation window sizes.
	 *
	 * @param {Object} options - Options object.
	 * @param {number} [options.maWindowSize] - New window size for moving average.
	 * @param {number} [options.stdWindowSize] - New window size for standard deviation.
	 */
	setIndicatorOptions(options = {}) {
		if (options.maWindowSize !== undefined) {
			this.movingAverage.windowSize = options.maWindowSize;
			// Invalidate the cache since parameters changed.
			this._lastCvdData = null;
		}
		if (options.stdWindowSize !== undefined) {
			this.stdDeviation.windowSize = options.stdWindowSize;
			this._lastCvdData = null;
		}
	}

	/**
	 * Renders the CVD candlestick chart.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The canvas 2D context.
	 * @param {Array} cvdData - Array of CVD candlestick data objects, each with at least { time, open, high, low, close, value }.
	 * @param {number} x - The x coordinate of the panel’s top-left corner.
	 * @param {number} y - The y coordinate of the panel’s top-left corner.
	 * @param {number} width - The width of the panel.
	 * @param {number} height - The height of the panel.
	 * @param {number} [panTimeOffset=0] - Horizontal pan offset (if any).
	 */
	render(ctx, cvdData, x, y, width, height, panTimeOffset = 0) {
		if (!cvdData || cvdData.length === 0) return;
		console.log('render cvd.js called');

		const candleWidth = this.options.width;
		const gap = this.options.gap;

		// Build a lookup table for time to index.
		const timeToIndexMap = {};
		cvdData.forEach((candle, i) => {
			timeToIndexMap[candle.time] = i;
		});

		// Compute min and max values from the CVD data.
		let minVal = Infinity,
			maxVal = -Infinity;
		cvdData.forEach((candle) => {
			minVal = Math.min(minVal, candle.low);
			maxVal = Math.max(maxVal, candle.high);
		});
		const range = maxVal - minVal || 1;

		// Mapping functions.
		const yMapper = (price) => y + height - ((price - minVal) / range) * height;
		const xMapper = (time) => {
			const index = timeToIndexMap[time];
			if (index === undefined) return x;
			return x + index * (candleWidth + gap) + candleWidth / 2 + panTimeOffset;
		};

		// Render each CVD candlestick.
		cvdData.forEach((candle, i) => {
			const xCenter = x + i * (candleWidth + gap) + candleWidth / 2 + panTimeOffset;
			const candleYMapper = (price) => y + height - ((price - minVal) / range) * height;
			this.candleRenderer.render(ctx, xCenter, candle, candleYMapper, candleWidth);
		});

		// --- Render Moving Average and Standard Deviation Bands ---
		// Only recalculate if the underlying data changed.
		if (this._lastCvdData !== cvdData) {
			// Calculate moving average once.
			const maPoints = this.movingAverage.calculate(cvdData);

			// Use cached moving average to calculate standard deviation.
			const stdPoints = this.stdDeviation.calculate(cvdData, maPoints);

			// Compute the upper and lower bands.
			const upperBand = maPoints.map((point, i) => ({
				time: point.time,
				value: point.value + stdPoints[i].value
			}));
			const lowerBand = maPoints.map((point, i) => ({
				time: point.time,
				value: point.value - stdPoints[i].value
			}));

			// Cache the calculated values.
			this._cachedMA = maPoints;
			this._cachedStd = stdPoints;
			this._cachedUpper = upperBand;
			this._cachedLower = lowerBand;
			this._lastCvdData = cvdData;
		}

		// Render the indicator lines using the cached values.
		this.movingAverage.render(ctx, this._cachedMA, xMapper, yMapper);
		this.stdDeviation.render(ctx, this._cachedUpper, xMapper, yMapper);
		this.stdDeviation.render(ctx, this._cachedLower, xMapper, yMapper);
	}
}
