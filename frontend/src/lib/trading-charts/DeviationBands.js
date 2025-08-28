// DeviationBands.js
import { Line } from './Line.js';

export class DeviationBands {
	/**
	 * @param {Object} options - Configuration options.
	 * @param {string} [options.lineColor='#FF0000'] - The color for the lines.
	 * @param {number} [options.lineWidth=2] - The width of the lines.
	 */
	constructor(options = {}) {
		this.lineColor = options.lineColor || '#FF0000';
		this.lineWidth = options.lineWidth || 1;
		this.lineRenderer = new Line({
			lineColor: this.lineColor,
			lineWidth: this.lineWidth
		});
	}

	/**
	 * Renders precomputed deviation bands onto a canvas context.
	 * Expects `data` to come directly from the backend.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The canvas context.
	 * @param {Array} bands - Array of backend-computed deviation band objects.
	 * @param {Function} xMapper - Maps `time` to x position.
	 * @param {Function} yMapper - Maps value to y position.
	 */
	render(ctx, bands, xMapper, yMapper) {
		if (!bands || bands.length === 0) return;

		// Extract lines from backend-supplied bands, filtering out invalid values
		// Skip points where values are 0, undefined, or NaN to avoid vertical lines
		const vwapPoints = bands
			.filter(b => b.vwap && b.vwap > 0 && !isNaN(b.vwap))
			.map((b) => ({ time: b.time, value: b.vwap }));
		const outerUpperPoints = bands
			.filter(b => b.outer_upper && b.outer_upper > 0 && !isNaN(b.outer_upper))
			.map((b) => ({ time: b.time, value: b.outer_upper }));
		const outerLowerPoints = bands
			.filter(b => b.outer_lower && b.outer_lower > 0 && !isNaN(b.outer_lower))
			.map((b) => ({ time: b.time, value: b.outer_lower }));
		const innerUpperPoints = bands
			.filter(b => b.inner_upper && b.inner_upper > 0 && !isNaN(b.inner_upper))
			.map((b) => ({ time: b.time, value: b.inner_upper }));
		const innerLowerPoints = bands
			.filter(b => b.inner_lower && b.inner_lower > 0 && !isNaN(b.inner_lower))
			.map((b) => ({ time: b.time, value: b.inner_lower }));

		// Only render if we have valid points
		if (vwapPoints.length > 0) this.lineRenderer.render(ctx, vwapPoints, xMapper, yMapper);
		if (outerUpperPoints.length > 0) this.lineRenderer.render(ctx, outerUpperPoints, xMapper, yMapper);
		if (outerLowerPoints.length > 0) this.lineRenderer.render(ctx, outerLowerPoints, xMapper, yMapper);
		if (innerUpperPoints.length > 0) this.lineRenderer.render(ctx, innerUpperPoints, xMapper, yMapper);
		if (innerLowerPoints.length > 0) this.lineRenderer.render(ctx, innerLowerPoints, xMapper, yMapper);
	}
}
