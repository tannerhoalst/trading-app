import { Line } from './line.js';

class PerpImbalance {
	/**
	 * Creates a new instance of the PerpImbalance indicator.
	 * @param {Object} options - Options for rendering.
	 * @param {number} options.barWidth - The width (in CSS pixels) for each background bar.
	 * @param {number} [options.gap=0] - The gap (in CSS pixels) between bars.
	 */
	constructor(options = {}) {
		this.options = {
			barWidth: options.barWidth || 1,
			gap: options.gap !== undefined ? options.gap : 0
		};
		// Set an alpha parameter for the exponential transformation.
		this.alpha = options.alpha || 0.05;

		// Create an offscreen canvas for caching the rendered pixel map.
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');

		// Device pixel ratio for high-resolution displays.
		this.dpr = window.devicePixelRatio || 1;

		// Extra vertical padding (in pixels) to prevent clipping at the top/bottom.
		this.padding = 5;

		// Dimensions and data.
		this.width = 0;
		this.height = 0;
		this.data = [];

		// Flag to indicate when the offscreen canvas (pixel map) is outdated.
		this.pixelMapDirty = true;

		// Cache the line renderers so they aren't recreated on every render.
		this.perpLine = new Line({ lineColor: 'white', lineWidth: 1 });
		this.spotLine = new Line({ lineColor: 'yellow', lineWidth: 1 });
	}

	/**
	 * Sets new data and marks the pixel map as dirty.
	 * @param {Array} data - Array of data objects.
	 */
	updateData(data) {
		this.data = data;
		this.pixelMapDirty = true;
	}

	/**
	 * Updates the dimensions of the offscreen canvas.
	 * @param {number} visibleWidth - The visible panel width.
	 * @param {number} visibleHeight - The visible panel height.
	 */
	updateDimensions(visibleWidth, visibleHeight) {
		this.height = visibleHeight;
		// Use a fallback width (visibleWidth) if no data is available.
		const totalChartWidth =
			this.data.length > 0
				? this.data.length * (this.options.barWidth + this.options.gap)
				: visibleWidth;
		this.width = visibleWidth;

		// Set the offscreen canvas to cover the full chart width plus extra vertical padding.
		this.offscreenCanvas.width = totalChartWidth * this.dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		this.pixelMapDirty = true;
	}

	/**
	 * Pre-renders the entire indicator (background bars and lines) onto the offscreen canvas.
	 */
	updatePixelMap() {
		const ctx = this.offscreenCtx;
		const barWidth = this.options.barWidth;
		const gap = this.options.gap;
		// Use a fallback width if there's no data.
		const totalChartWidth = this.data.length > 0 ? this.data.length * (barWidth + gap) : this.width;

		// If there's no data, clear the canvas and mark as updated.
		if (!this.data.length) {
			ctx.clearRect(0, 0, totalChartWidth, this.height + 2 * this.padding);
			this.pixelMapDirty = false;
			return;
		}

		// Clear the offscreen canvas.
		ctx.clearRect(0, 0, totalChartWidth, this.height + 2 * this.padding);

		// Arrays to store the line data (in normalized percentage values).
		const perpLineDataPct = [];
		const spotLineDataPct = [];

		// Use running variables to calculate historical min and max values.
		let runningPerpMin = Infinity;
		let runningPerpMax = -Infinity;
		let runningSpotMin = Infinity;
		let runningSpotMax = -Infinity;

		for (let i = 0; i < this.data.length; i++) {
			const d = this.data[i];
			let perpVal, spotVal;
			if (d.close && d.close.perp != null && d.close.spot != null) {
				perpVal = d.close.perp;
				spotVal = d.close.spot;
			} else if (d.perpCvd != null && d.spotCvd != null) {
				perpVal = d.perpCvd;
				spotVal = d.spotCvd;
			} else {
				continue;
			}

			// For the first data point, use its value as the historical baseline.
			const histPerpMin = i === 0 ? perpVal : runningPerpMin;
			const histPerpMax = i === 0 ? perpVal : runningPerpMax;
			const histSpotMin = i === 0 ? spotVal : runningSpotMin;
			const histSpotMax = i === 0 ? spotVal : runningSpotMax;

			// Compute normalized percentages (default to 0.5 if range is zero).
			let perpPct = 0.5,
				spotPct = 0.5;
			if (histPerpMax > histPerpMin) {
				perpPct = (perpVal - histPerpMin) / (histPerpMax - histPerpMin);
			}
			if (histSpotMax > histSpotMin) {
				spotPct = (spotVal - histSpotMin) / (histSpotMax - histSpotMin);
			}

			// Save percentage values for line rendering.
			perpLineDataPct.push({ time: i, value: perpPct });
			spotLineDataPct.push({ time: i, value: spotPct });

			// Calculate the weighted relative difference for the background color.
			const shiftedPerp = perpPct - 0.5;
			const shiftedSpot = spotPct - 0.5;
			const weightedPerp = this.expTransform(shiftedPerp, this.alpha);
			const weightedSpot = this.expTransform(shiftedSpot, this.alpha);
			const relative = weightedPerp - weightedSpot;
			const fillColor = this.getRelativeColor(relative);

			// Compute the x position for the background bar.
			const xCenter = i * (barWidth + gap) + barWidth / 2;
			const xBar = xCenter - barWidth / 2;
			ctx.fillStyle = fillColor;
			// Draw the bar using the top padding offset.
			ctx.fillRect(xBar, this.padding, barWidth, this.height);

			// Update the running min and max AFTER processing the current bar.
			runningPerpMin = Math.min(runningPerpMin, perpVal);
			runningPerpMax = Math.max(runningPerpMax, perpVal);
			runningSpotMin = Math.min(runningSpotMin, spotVal);
			runningSpotMax = Math.max(runningSpotMax, spotVal);
		}

		// Mapping functions to convert data values to canvas coordinates.
		const xMapper = (time) => time * (barWidth + gap) + barWidth / 2;
		// For line data (percentages), 0 maps to the bottom and 1 maps to the top.
		const yMapperPct = (value) => this.padding + this.height - value * this.height;

		// Render the lines using the cached line renderers.
		this.perpLine.render(ctx, perpLineDataPct, xMapper, yMapperPct);
		this.spotLine.render(ctx, spotLineDataPct, xMapper, yMapperPct);

		// Mark the pixel map as updated.
		this.pixelMapDirty = false;
	}

	/**
	 * Applies an exponential transformation to emphasize extremes.
	 * @param {number} x - The value (normalized value minus 0.5).
	 * @param {number} alpha - A parameter controlling the steepness.
	 * @returns {number} - The transformed value.
	 */
	expTransform(x, alpha) {
		const absx = Math.abs(x);
		const factor = (Math.exp(absx / alpha) - 1) / (Math.exp(0.5 / alpha) - 1);
		return Math.sign(x) * factor;
	}

	/**
	 * Returns an RGBA color string based on a value in the range [-1, 1].
	 * @param {number} relative - A number in the range [-1, 1].
	 * @returns {string} - An RGBA color string.
	 */
	getRelativeColor(relative) {
		const clamped = Math.max(-1, Math.min(1, relative));
		const opacity = Math.abs(clamped);
		if (clamped > 0) {
			return `rgba(255, 0, 0, ${opacity})`;
		} else if (clamped < 0) {
			return `rgba(0, 0, 255, ${opacity})`;
		} else {
			return 'rgba(0, 0, 0, 1)';
		}
	}

	/**
	 * Renders the visible portion of the cached pixel map onto the main canvas.
	 * @param {CanvasRenderingContext2D} ctx - The main canvas context.
	 * @param {number} x - The x position on the main canvas where rendering begins.
	 * @param {number} y - The y position on the main canvas where rendering begins.
	 * @param {number} panelWidth - The visible width of the panel.
	 * @param {number} panelHeight - The visible height of the panel.
	 * @param {number} panTimeOffset - Horizontal panning offset.
	 */
	render(ctx, x, y, panelWidth, panelHeight, panTimeOffset = 0) {
		// Update the pixel map if needed.
		this.updatePixelMap();
		// Ensure the offscreen canvas has nonzero dimensions.
		if (this.offscreenCanvas.width === 0 || this.offscreenCanvas.height === 0) return;
		// Calculate the source x coordinate using the panning offset.
		const sx = -panTimeOffset;
		const sy = 0; // No vertical panning applied.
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
}

export default PerpImbalance;
