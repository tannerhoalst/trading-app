// PerpImbalance.js

class PerpImbalance {
	/**
	 * Creates a new instance of the PerpImbalance indicator.
	 * @param {Object} options - Options for rendering.
	 * @param {number} options.barWidth - The width (in CSS pixels) for each background bar.
	 * @param {number} [options.gap=0] - The gap (in CSS pixels) between bars.
	 */
	constructor(options = {}) {
		this.options = {
			barWidth: options.barWidth || 1, // default to 1px if not provided
			gap: options.gap !== undefined ? options.gap : 0
		};
	}

	/**
	 * Returns an RGBA color string based on the raw difference using the provided global min and max.
	 * The absolute value of the normalized difference determines the opacity.
	 *
	 * @param {number} raw - The raw difference (perp - spot) for a data point.
	 * @param {number} globalMin - The global minimum raw difference.
	 * @param {number} globalMax - The global maximum raw difference.
	 * @returns {string} - An RGBA color string.
	 */
	getColor(raw, globalMin, globalMax) {
		if (globalMax === globalMin) {
			if (raw > 0) return 'rgba(255, 0, 0, 1)';
			else if (raw < 0) return 'rgba(0, 0, 255, 1)';
			else return 'rgba(0, 0, 0, 1)';
		}
		let normalized = ((raw - globalMin) / (globalMax - globalMin)) * 2 - 1;
		normalized = Math.max(-1, Math.min(1, normalized));
		const opacity = Math.abs(normalized);
		return normalized > 0
			? `rgba(255, 0, 0, ${opacity})`
			: normalized < 0
				? `rgba(0, 0, 255, ${opacity})`
				: 'rgba(0, 0, 0, 1)';
	}

	/**
	 * Renders the background for each data point based on its perp imbalance.
	 * Each data point is drawn as a 1px‑wide vertical rectangle.
	 * The x position is calculated similarly to VolumeChart:
	 *   xCenter = xOrigin + i * (barWidth + gapCss) + barWidth/2 + panTimeOffset.
	 *
	 * Global min and max values (computed from the entire data array) are used for normalization.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The canvas drawing context.
	 * @param {Array} data - Array of data objects (each with a "time" property and either:
	 *     legacy: { perpCvd, spotCvd } or new: { open: {...}, close: { perp, spot } }).
	 * @param {number} xOrigin - The x-coordinate of the panel.
	 * @param {number} yOrigin - The y-coordinate of the panel.
	 * @param {number} panelWidth - The width of the panel.
	 * @param {number} panelHeight - The height of the panel.
	 * @param {number} panTimeOffset - A horizontal offset (if panning is applied).
	 */
	render(ctx, data, xOrigin, yOrigin, panelWidth, panelHeight, panTimeOffset) {
		if (!data.length) return;

		const barWidth = this.options.barWidth;
		const gapCss = this.options.gap;

		// Compute global min and max raw differences over the entire dataset.
		let globalMin = Infinity;
		let globalMax = -Infinity;
		for (let i = 0; i < data.length; i++) {
			const d = data[i];
			let raw;
			if (d.close && d.close.perp != null && d.close.spot != null) {
				raw = d.close.perp - d.close.spot;
			} else if (d.perpCvd != null && d.spotCvd != null) {
				raw = d.perpCvd - d.spotCvd;
			} else {
				continue;
			}
			if (raw < globalMin) globalMin = raw;
			if (raw > globalMax) globalMax = raw;
		}

		ctx.save();
		ctx.beginPath();
		ctx.rect(xOrigin, yOrigin, panelWidth, panelHeight);
		ctx.clip();

		// Iterate over data by index.
		for (let i = 0; i < data.length; i++) {
			const d = data[i];
			let raw;
			if (d.close && d.close.perp != null && d.close.spot != null) {
				raw = d.close.perp - d.close.spot;
			} else if (d.perpCvd != null && d.spotCvd != null) {
				raw = d.perpCvd - d.spotCvd;
			} else {
				continue;
			}
			const fillColor = this.getColor(raw, globalMin, globalMax);
			// Compute x position using the same logic as VolumeChart.
			// xCenter = xOrigin + i * (barWidth + gapCss) + barWidth/2 + panTimeOffset.
			const xCenter = xOrigin + i * (barWidth + gapCss) + barWidth / 2 + panTimeOffset;
			const xBar = xCenter - barWidth / 2;
			ctx.fillStyle = fillColor;
			ctx.fillRect(xBar, yOrigin, barWidth, panelHeight);
		}
		ctx.restore();
	}
}

export default PerpImbalance;
