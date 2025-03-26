// tapeSpeed.js
import { Line } from './line.js';

export class TapeSpeed {
	constructor(options = {}) {
		this.line = new Line({
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1,
			dashPattern: options.dashPattern || []
		});
		// Data: array of objects with { time, value }
		this.data = [];
		// Padding similar to Chart.js to avoid clipping.
		this.padding = 5;
		// Create an offscreen canvas to pre-render the full tape speed line.
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		// Dimensions to be set later.
		this.totalChartWidth = 0; // full width (in CSS pixels) for the entire tape speed line
		this.visibleWidth = 0; // visible panel width
		this.visibleHeight = 0; // visible panel height
	}

	/**
	 * Update the tape speed data.
	 * @param {Array} data - Array of data points with { time, value }.
	 */
	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
	}

	/**
	 * Update the offscreen canvas dimensions and rebuild the pixel map.
	 *
	 * @param {number} totalChartWidth - Full width for the tape speed line (in CSS pixels).
	 *        (Typically derived from the candle chart offscreen canvas width.)
	 * @param {number} visibleWidth - Visible width of the tape speed panel.
	 * @param {number} visibleHeight - Visible height of the tape speed panel.
	 * @param {number} dpr - Device pixel ratio.
	 */
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.offscreenCanvas.width = totalChartWidth * dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * dpr;
		this.offscreenCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
		// Pre-render the entire tape speed line.
		this.updatePixelMap();
	}

	/**
	 * Pre-render the tape speed line on the offscreen canvas.
	 */
	updatePixelMap() {
		if (!this.data.length) return;
		// Determine full time domain.
		const times = this.data.map((point) => point.time);
		const minTime = Math.min(...times);
		const maxTime = Math.max(...times);
		// Determine value domain.
		const values = this.data.map((point) => point.value);
		const minValue = Math.min(...values);
		const maxValue = Math.max(...values);
		const valueRange = maxValue - minValue || 1;

		// xMapper: Map a time value over the full offscreen width.
		const xMapper = (time) => {
			const scale = this.totalChartWidth / (maxTime - minTime);
			return (time - minTime) * scale;
		};

		// yMapper: Map a value to a y-coordinate (inverting so higher values are toward the top).
		const yMapper = (value) => {
			return (
				this.padding + this.visibleHeight - ((value - minValue) / valueRange) * this.visibleHeight
			);
		};

		// Clear the offscreen canvas.
		this.offscreenCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight + 2 * this.padding);
		// Render the line onto the offscreen canvas.
		this.line.render(this.offscreenCtx, this.data, xMapper, yMapper);
	}

	/**
	 * Render the visible portion of the tape speed indicator.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The main canvas context.
	 * @param {number} x - The x position where the tape speed panel begins.
	 * @param {number} y - The y position where the tape speed panel begins.
	 * @param {number} visibleWidth - The visible width of the tape speed panel.
	 * @param {number} visibleHeight - The visible height of the tape speed panel.
	 * @param {number} panTimeOffset - The pan offset (in CSS pixels).
	 * @param {number} dpr - Device pixel ratio.
	 */
	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset, dpr) {
		if (!this.data.length) return;
		// Here, panTimeOffset shifts the source rectangle (just like in Chart.js).
		const sx = -panTimeOffset;
		// Use the same top padding as when rendering offscreen.
		const sy = this.padding;
		ctx.drawImage(
			this.offscreenCanvas,
			sx * dpr,
			sy * dpr,
			visibleWidth * dpr,
			visibleHeight * dpr,
			x,
			y,
			visibleWidth,
			visibleHeight
		);
	}
}
