// DeviationBands.js

export class DeviationBands {
	/**
	 * @param {Object} options - Configuration options.
	 * @param {string} [options.lineColor='#333'] - The color for the lines.
	 * @param {number} [options.lineWidth=1] - The width of the lines.
	 */
	constructor(options = {}) {
		this.lineColor = options.lineColor || '#333';
		this.lineWidth = options.lineWidth || 1;
	}

	/**
	 * Renders a line on the canvas
	 */
	renderLine(ctx, points) {
		if (points.length < 2) return;

		ctx.save();
		ctx.strokeStyle = this.lineColor;
		ctx.lineWidth = this.lineWidth;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.beginPath();

		ctx.moveTo(points[0].x, points[0].y);
		for (let i = 1; i < points.length; i++) {
			ctx.lineTo(points[i].x, points[i].y);
		}

		ctx.stroke();
		ctx.restore();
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
			.filter((b) => b.vwap && b.vwap > 0 && !isNaN(b.vwap))
			.map((b) => ({ time: b.time, value: b.vwap }));
		const outerUpperPoints = bands
			.filter((b) => b.outer_upper && b.outer_upper > 0 && !isNaN(b.outer_upper))
			.map((b) => ({ time: b.time, value: b.outer_upper }));
		const outerLowerPoints = bands
			.filter((b) => b.outer_lower && b.outer_lower > 0 && !isNaN(b.outer_lower))
			.map((b) => ({ time: b.time, value: b.outer_lower }));
		const innerUpperPoints = bands
			.filter((b) => b.inner_upper && b.inner_upper > 0 && !isNaN(b.inner_upper))
			.map((b) => ({ time: b.time, value: b.inner_upper }));
		const innerLowerPoints = bands
			.filter((b) => b.inner_lower && b.inner_lower > 0 && !isNaN(b.inner_lower))
			.map((b) => ({ time: b.time, value: b.inner_lower }));

		// Convert points to canvas coordinates and render
		const convertPoints = (points) =>
			points.map((p) => ({
				x: xMapper(p.time),
				y: yMapper(p.value)
			}));

		// All deviation-band lines remain structurally neutral. Signal colors belong to a separate
		// condition layer and must not be inferred from ordinary upper/lower band position.
		if (vwapPoints.length > 0) this.renderLine(ctx, convertPoints(vwapPoints));
		if (outerUpperPoints.length > 0) this.renderLine(ctx, convertPoints(outerUpperPoints));
		if (outerLowerPoints.length > 0) this.renderLine(ctx, convertPoints(outerLowerPoints));
		if (innerUpperPoints.length > 0) this.renderLine(ctx, convertPoints(innerUpperPoints));
		if (innerLowerPoints.length > 0) this.renderLine(ctx, convertPoints(innerLowerPoints));
	}
}
