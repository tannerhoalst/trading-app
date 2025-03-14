// StandardDeviation.js
import { Line } from './line.js';

export class StandardDeviation {
	constructor(options = {}) {
		this.windowSize = options.windowSize || 15;
		this.lineColor = options.lineColor || '#FFFFFF';
		this.lineWidth = options.lineWidth || 1;
		this.lineRenderer = new Line({
			lineColor: this.lineColor,
			lineWidth: this.lineWidth
		});
		// Cache to avoid recalculation.
		this._lastData = null;
		this._lastMovingAvg = null;
		this._cachedPoints = null;
	}

	// Calculate standard deviation based on a precomputed moving average.
	calculate(data, movingAvg) {
		// Check if the same data and moving average are being used.
		if (this._lastData === data && this._lastMovingAvg === movingAvg && this._cachedPoints) {
			return this._cachedPoints;
		}
		console.log('calculating standard deviation');
		this._cachedPoints = data.map((d, i, arr) => {
			const start = Math.max(0, i - this.windowSize + 1);
			const subset = arr.slice(start, i + 1);
			const mean = movingAvg[i].value;
			const variance =
				subset.reduce((acc, pt) => acc + Math.pow(pt.value - mean, 2), 0) / subset.length;
			return {
				time: d.time,
				value: Math.sqrt(variance)
			};
		});
		// Update cache references.
		this._lastData = data;
		this._lastMovingAvg = movingAvg;
		return this._cachedPoints;
	}

	// Render standard deviation line.
	render(ctx, points, xMapper, yMapper) {
		console.log('rendering standard deviation');
		// Use precomputed points directly.
		this.lineRenderer.render(ctx, points, xMapper, yMapper);
	}
}
