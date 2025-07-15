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

		// Extract lines from backend-supplied bands
		const vwapPoints = bands.map((b) => ({ time: b.time, value: b.vwap }));
		const outerUpperPoints = bands.map((b) => ({ time: b.time, value: b.outer_upper }));
		const outerLowerPoints = bands.map((b) => ({ time: b.time, value: b.outer_lower }));
		const innerUpperPoints = bands.map((b) => ({ time: b.time, value: b.inner_upper }));
		const innerLowerPoints = bands.map((b) => ({ time: b.time, value: b.inner_lower }));

		this.lineRenderer.render(ctx, vwapPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, outerUpperPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, outerLowerPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, innerUpperPoints, xMapper, yMapper);
		this.lineRenderer.render(ctx, innerLowerPoints, xMapper, yMapper);
	}
}
