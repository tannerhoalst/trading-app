// DeviationBands.js
import { Line } from './line.js';

export class DeviationBands {
	/**
	 * @param {Object} options - Configuration options.
	 * @param {number} [options.multiplier=2.5] - The standard deviation multiplier for the outer bands.
	 * @param {string} [options.lineColor='#FF0000'] - The color for the lines.
	 * @param {number} [options.lineWidth=2] - The width of the lines.
	 */
	constructor(options = {}) {
		this.multiplier = options.multiplier || 2.5;
		this.lineColor = options.lineColor || '#FF0000';
		this.lineWidth = options.lineWidth || 1;
		this.lineRenderer = new Line({
			lineColor: this.lineColor,
			lineWidth: this.lineWidth
		});
		// Cache to avoid recalculations if the same data is passed in.
		this._lastData = null;
		this._cachedBands = null;
	}

	/**
	 * Calculates deviation bands (VWAP, std, outer & inner bands) for each point in the data.
	 * Each data point should have the properties: high, low, close, volume, and time.
	 *
	 * Uses a weighted average (VWAP) and a weighted version of Welford’s algorithm to compute
	 * the standard deviation cumulatively.
	 *
	 * @param {Array} data - An array of price data objects.
	 * @returns {Array|null} - An array of objects containing the computed bands for each time step,
	 *                         or null if no data is provided.
	 */
	calculate(data) {
		if (!data || data.length === 0) {
			return null;
		}

		// Check cache: if data length and first element's time match, reuse cached result.
		if (
			this._lastData &&
			this._lastData.length === data.length &&
			this._lastData[0].time === data[0].time
		) {
			return this._cachedBands;
		}

		console.log('calculating deviation bands');
		let sumWeights = 0;
		let weightedMean = 0; // This will become the VWAP.
		let S = 0; // Accumulator for the weighted variance.
		const bands = [];

		// Loop over data cumulatively.
		for (let i = 0; i < data.length; i++) {
			const point = data[i];
			const typicalPrice = (point.high + point.low + point.close) / 3;
			const weight = point.volume;

			// If volume is zero, skip updating but still record the previous band if available.
			if (weight === 0) {
				if (bands.length > 0) {
					// Use the previous computed bands and update the time.
					bands.push({ ...bands[bands.length - 1], time: point.time });
				} else {
					bands.push({
						time: point.time,
						vwap: 0,
						std: 0,
						outerUpper: 0,
						outerLower: 0,
						innerUpper: 0,
						innerLower: 0
					});
				}
				continue;
			}

			const newSumWeights = sumWeights + weight;
			const delta = typicalPrice - weightedMean;
			weightedMean = weightedMean + (weight / newSumWeights) * delta;
			S = S + weight * (typicalPrice - weightedMean) * delta;
			sumWeights = newSumWeights;

			const variance = sumWeights ? S / sumWeights : 0;
			const std = Math.sqrt(variance);
			const vwap = weightedMean;
			const outerUpper = vwap + this.multiplier * std;
			const outerLower = vwap - this.multiplier * std;
			const innerUpper = (vwap + outerUpper) / 2;
			const innerLower = (vwap + outerLower) / 2;

			bands.push({
				time: point.time,
				vwap,
				std,
				outerUpper,
				outerLower,
				innerUpper,
				innerLower
			});
		}

		this._lastData = data;
		this._cachedBands = bands;
		return bands;
	}

	/**
	 * Renders the deviation bands onto a canvas context.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The canvas context.
	 * @param {Array} data - An array of price data objects.
	 * @param {Function} xMapper - A function to map the time to an x coordinate.
	 * @param {Function} yMapper - A function to map a value to a y coordinate.
	 */
	render(ctx, data, xMapper, yMapper) {
		console.log('rendering deviation bands');
		const bands = this.calculate(data);
		if (!bands) return;

		// Extract individual series for each band.
		const vwapPoints = bands.map((b) => ({ time: b.time, value: b.vwap }));
		const outerUpperPoints = bands.map((b) => ({ time: b.time, value: b.outerUpper }));
		const outerLowerPoints = bands.map((b) => ({ time: b.time, value: b.outerLower }));
		const innerUpperPoints = bands.map((b) => ({ time: b.time, value: b.innerUpper }));
		const innerLowerPoints = bands.map((b) => ({ time: b.time, value: b.innerLower }));

		// Render each line. You may customize the rendering (e.g., different colors) as needed.
		this.lineRenderer.render(ctx, vwapPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, outerUpperPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, outerLowerPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, innerUpperPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, innerLowerPoints, xMapper, yMapper);
	}
}
