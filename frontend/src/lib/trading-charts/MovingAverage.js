// MovingAverage.js
import { Line } from './line.js';

export class MovingAverage {
	constructor(options = {}) {
		this.windowSize = options.windowSize || 15;
		this.lineColor = options.lineColor || '#FFFFFF';
		this.lineWidth = options.lineWidth || 2;
		this.lineRenderer = new Line({
			lineColor: this.lineColor,
			lineWidth: this.lineWidth
		});
		// Cache to avoid recalculating if the same data is passed in.
		this._lastData = null;
		this._cachedPoints = null;
	}

	// Calculate moving average from an array of data points.
	calculate(data) {
		// If the same data array is used, return the cached result.
		if (this._lastData === data && this._cachedPoints) {
			return this._cachedPoints;
		}
		console.log('calculating moving average');
		this._cachedPoints = data.map((d, i, arr) => {
			const start = Math.max(0, i - this.windowSize + 1);
			const subset = arr.slice(start, i + 1);
			const sum = subset.reduce((acc, pt) => acc + pt.value, 0);
			return {
				time: d.time,
				value: sum / subset.length
			};
		});
		// Cache the current data reference.
		this._lastData = data;
		return this._cachedPoints;
	}

	// Render the moving average line using precomputed points.
	render(ctx, points, xMapper, yMapper) {
		console.log('rendering moving average');
		// Use the provided points directly; assume they've already been computed.
		this.lineRenderer.render(ctx, points, xMapper, yMapper);
	}
}
