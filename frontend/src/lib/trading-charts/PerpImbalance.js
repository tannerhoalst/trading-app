export class PerpImbalance {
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
	 * Pre-renders the entire indicator (background bars and dotted horizontal line) onto the offscreen canvas.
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

		// First pass: compute the global maximum absolute difference over the dataset.
		let globalMaxAbs = 0;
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

			const diff = perpVal - spotVal;
			globalMaxAbs = Math.max(globalMaxAbs, Math.abs(diff));
		}

		// Second pass: render each background bar.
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

			const diff = perpVal - spotVal;
			// Compute normalized value in range [-1, 1]. If globalMaxAbs is 0, default to 0.
			const relative = globalMaxAbs > 0 ? diff / globalMaxAbs : 0;
			const fillColor = this.getRelativeColor(relative);

			// Compute the x position for the background bar.
			const xCenter = i * (barWidth + gap) + barWidth / 2;
			const xBar = xCenter - barWidth / 2;
			ctx.fillStyle = fillColor;
			// Draw the bar using the top padding offset.
			ctx.fillRect(xBar, this.padding, barWidth, this.height);
		}

		// Draw a horizontal dotted line in the middle of the indicator.
		ctx.save();
		ctx.strokeStyle = 'rgba(255,255,255,0.7)';
		ctx.lineWidth = 1;
		ctx.setLineDash([1, 3]);
		ctx.beginPath();
		const yCenter = this.padding + this.height / 2;
		ctx.moveTo(0, yCenter);
		ctx.lineTo(totalChartWidth, yCenter);
		ctx.stroke();
		ctx.restore();

		this.pixelMapDirty = false;
	}

	/**
	 * Applies a parabolic transformation to the absolute normalized value.
	 * This function returns (|x|)^2, which is 0 when x is 0 and 1 when |x| is 1.
	 * @param {number} x - The input value (between 0 and 1).
	 * @returns {number} - The transformed value.
	 */
	parabolicTransform(x) {
		return Math.pow(x, 2);
	}

	/**
	 * Returns an RGBA color string based on a value in the range [-1, 1].
	 * Uses a parabolic transformation for a smooth, symmetric transition:
	 * minimal opacity near 0 and opacity 1 at the extremes.
	 * Positive values return shades of red (Perp CVD > Spot CVD), negative values return shades of blue (Perp CVD < Spot CVD),
	 * and zero returns black.
	 * @param {number} relative - A number in the range [-1, 1].
	 * @returns {string} - An RGBA color string.
	 */
	getRelativeColor(relative) {
		const clamped = Math.max(-1, Math.min(1, relative));
		// Apply the parabolic transformation on the absolute value.
		const opacity = this.parabolicTransform(Math.abs(clamped));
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
