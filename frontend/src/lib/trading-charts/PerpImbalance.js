// PerpImbalance.js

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
			barWidth: options.barWidth || 1, // default to 1px if not provided
			gap: options.gap !== undefined ? options.gap : 0
		};
		// Set an alpha parameter for the exponential transformation.
		this.alpha = options.alpha || 0.125;
	}

	/**
	 * Applies an exponential transformation to emphasize extremes.
	 * The input value should be in the range [-0.5, 0.5]. The function maps -0.5 to -1 and 0.5 to 1.
	 *
	 * @param {number} x - The value (normalized value minus 0.5).
	 * @param {number} alpha - A parameter controlling the steepness.
	 * @returns {number} - The transformed value in approximately [-1, 1].
	 */
	expTransform(x, alpha) {
		// x is in [-0.5, 0.5]. Compute the exponential transformation.
		const absx = Math.abs(x);
		const factor = (Math.exp(absx / alpha) - 1) / (Math.exp(0.5 / alpha) - 1);
		return Math.sign(x) * factor;
	}

	/**
	 * Returns an RGBA color string based on the relative percentage difference.
	 * If the relative value is 1 (or near 1) the result is pure red,
	 * if -1 (or near -1) it's pure blue, with opacity proportional to the magnitude.
	 *
	 * @param {number} relative - The computed value in the range [-1, 1].
	 * @returns {string} - An RGBA color string.
	 */
	getRelativeColor(relative) {
		// Clamp to [-1, 1]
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
	 * Renders the background bars and then draws two lines for the perp and spot CVD values.
	 * The background bars are colored based on a weighted relative difference that uses an exponential
	 * transformation to accentuate the extremes.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The canvas drawing context.
	 * @param {Array} data - Array of data objects.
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

		// Compute the individual min/max for perp and spot CVD.
		let perpMin = Infinity,
			perpMax = -Infinity;
		let spotMin = Infinity,
			spotMax = -Infinity;
		for (let i = 0; i < data.length; i++) {
			const d = data[i];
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
			perpMin = Math.min(perpMin, perpVal);
			perpMax = Math.max(perpMax, perpVal);
			spotMin = Math.min(spotMin, spotVal);
			spotMax = Math.max(spotMax, spotVal);
		}

		// Clip drawing to panel area.
		ctx.save();
		ctx.beginPath();
		ctx.rect(xOrigin, yOrigin, panelWidth, panelHeight);
		ctx.clip();

		// Render background bars using the exponential weighting.
		for (let i = 0; i < data.length; i++) {
			const d = data[i];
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
			const perpPct = (perpVal - perpMin) / (perpMax - perpMin); // [0, 1]
			const spotPct = (spotVal - spotMin) / (spotMax - spotMin); // [0, 1]

			// Shift to [-0.5, 0.5]
			const shiftedPerp = perpPct - 0.5;
			const shiftedSpot = spotPct - 0.5;
			// Apply the exponential transformation.
			const weightedPerp = this.expTransform(shiftedPerp, this.alpha);
			const weightedSpot = this.expTransform(shiftedSpot, this.alpha);
			// Compute relative difference.
			const relative = weightedPerp - weightedSpot;

			const fillColor = this.getRelativeColor(relative);

			const xCenter = xOrigin + i * (barWidth + gapCss) + barWidth / 2 + panTimeOffset;
			const xBar = xCenter - barWidth / 2;
			ctx.fillStyle = fillColor;
			ctx.fillRect(xBar, yOrigin, barWidth, panelHeight);
		}

		// ----------------------------
		// PART 2: CVD Lines (Percentage Scaling)
		// ----------------------------
		const perpLineDataPct = [];
		const spotLineDataPct = [];
		for (let i = 0; i < data.length; i++) {
			const d = data[i];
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
			const perpPct = (perpVal - perpMin) / (perpMax - perpMin);
			const spotPct = (spotVal - spotMin) / (spotMax - spotMin);
			perpLineDataPct.push({ time: i, value: perpPct });
			spotLineDataPct.push({ time: i, value: spotPct });
		}

		const xMapper = (time) => xOrigin + time * (barWidth + gapCss) + barWidth / 2 + panTimeOffset;
		// For percentage data, 0 maps to the bottom and 1 maps to the top.
		const yMapperPct = (value) => yOrigin + panelHeight - value * panelHeight;

		// Render the white perp CVD line.
		const perpLine = new Line({ lineColor: 'white', lineWidth: 1 });
		perpLine.render(ctx, perpLineDataPct, xMapper, yMapperPct);

		// Render the green spot CVD line.
		const spotLine = new Line({ lineColor: 'yellow', lineWidth: 1 });
		spotLine.render(ctx, spotLineDataPct, xMapper, yMapperPct);

		ctx.restore();
	}
}

export default PerpImbalance;
