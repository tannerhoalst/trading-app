import { Line } from './line.js';

export class Premium {
	constructor(options = {}) {
		this.line = new Line({
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1,
			// Use an empty dash pattern for the premium line itself if you want it solid;
			// the center line is drawn separately with a dotted pattern.
			dashPattern: options.dashPattern || []
		});
		// Data: array of objects with { time, close: { perp, spot } }
		this.data = [];
		// Padding similar to Chart.js to avoid clipping.
		this.padding = 5;
		// Create an offscreen canvas to pre-render the premium line.
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		// Dimensions to be set later.
		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		// Cached mapped points.
		this.mappedPoints = [];
	}

	/**
	 * Update the premium data.
	 * @param {Array} data - Array of data points with { time, close: { perp, spot } }.
	 */
	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		this.updatePixelMap();
	}

	/**
	 * Update the offscreen canvas dimensions and rebuild the pixel map.
	 *
	 * @param {number} totalChartWidth - Full width for the premium line (in CSS pixels).
	 * @param {number} visibleWidth - Visible width of the premium panel.
	 * @param {number} visibleHeight - Visible height of the premium panel.
	 * @param {number} dpr - Device pixel ratio.
	 */
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.offscreenCanvas.width = totalChartWidth * dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * dpr;
		this.offscreenCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
		this.updatePixelMap();
	}

	/**
	 * Pre-render the premium line on the offscreen canvas.
	 * For each data point, the premium is computed as:
	 *    premium = ((close.perp - close.spot) / close.spot) * 100
	 * The maximum absolute premium defines the range.
	 * The y position is computed so that:
	 *   - A premium of 0 maps to the midline,
	 *   - A premium of +M maps to y = padding (top),
	 *   - A premium of –M maps to y = padding + visibleHeight (bottom).
	 */
	updatePixelMap() {
		if (!this.data.length) return;

		// Determine time domain.
		const times = this.data.map((point) => point.time);
		const minTime = Math.min(...times);
		const maxTime = Math.max(...times);

		// Compute premium for each data point.
		const premiums = this.data.map((point) => {
			if (
				point.close &&
				point.close.perp != null &&
				point.close.spot != null &&
				point.close.spot !== 0
			) {
				return ((point.close.perp - point.close.spot) / point.close.spot) * 100;
			}
			return 0;
		});

		// Determine the maximum absolute premium.
		const maxPremium = Math.max(...premiums.map((p) => Math.abs(p))) || 1;

		// Compute scale for x mapping.
		const xScale = this.totalChartWidth / (maxTime - minTime);

		// Map each data point.
		// We use: y = padding + (0.5 - (premium/(2*maxPremium))) * visibleHeight.
		this.mappedPoints = this.data.map((point, i) => {
			const x = (point.time - minTime) * xScale;
			const premium = premiums[i];
			const y = this.padding + (0.5 - premium / (2 * maxPremium)) * this.visibleHeight;
			return { x, y };
		});

		// Clear the offscreen canvas.
		this.offscreenCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight + 2 * this.padding);

		// Draw the premium line using cached mapped points.
		this.offscreenCtx.save();
		this.offscreenCtx.beginPath();
		if (this.mappedPoints.length) {
			this.offscreenCtx.moveTo(this.mappedPoints[0].x, this.mappedPoints[0].y);
			for (let i = 1; i < this.mappedPoints.length; i++) {
				this.offscreenCtx.lineTo(this.mappedPoints[i].x, this.mappedPoints[i].y);
			}
		}
		this.offscreenCtx.strokeStyle = this.line.options.lineColor;
		this.offscreenCtx.lineWidth = this.line.options.lineWidth;
		if (this.line.options.dashPattern.length > 0) {
			this.offscreenCtx.setLineDash(this.line.options.dashPattern);
		}
		this.offscreenCtx.stroke();
		this.offscreenCtx.restore();

		// Draw a horizontal dotted center line.
		this.offscreenCtx.save();
		this.offscreenCtx.beginPath();
		this.offscreenCtx.strokeStyle = 'rgba(255,255,255,0.7)';
		this.offscreenCtx.lineWidth = 1;
		this.offscreenCtx.setLineDash([1, 3]);
		const yCenter = this.padding + this.visibleHeight / 2;
		this.offscreenCtx.moveTo(0, yCenter);
		this.offscreenCtx.lineTo(this.totalChartWidth, yCenter);
		this.offscreenCtx.stroke();
		this.offscreenCtx.restore();
	}

	/**
	 * Render the visible portion of the cached offscreen canvas onto the main canvas.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The main canvas context.
	 * @param {number} x - The x position where the premium panel begins.
	 * @param {number} y - The y position where the premium panel begins.
	 * @param {number} visibleWidth - The visible width of the premium panel.
	 * @param {number} visibleHeight - The visible height of the premium panel.
	 * @param {number} panTimeOffset - The horizontal panning offset (in CSS pixels).
	 * @param {number} dpr - Device pixel ratio.
	 */
	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset, dpr) {
		if (!this.data.length) return;
		const sx = -panTimeOffset;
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
