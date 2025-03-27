import { Candlestick } from './candlestick.js';

export class Premium {
	constructor(options = {}) {
		// Use the provided barWidth (if any) for crisp 1px candles.
		this.candlestick = new Candlestick({
			upColor: options.upColor || '#4bffb5',
			downColor: options.downColor || '#ff4976',
			borderUpColor: options.borderUpColor || '#4bffb5',
			borderDownColor: options.borderDownColor || '#ff4976',
			wickUpColor: options.wickUpColor || '#838ca1',
			wickDownColor: options.wickDownColor || '#838ca1',
			width: options.barWidth || 1, // use barWidth from options
			gap: options.gap !== undefined ? options.gap : 0
		});
		// Data: array of objects with { time, close: { perp, spot } }.
		this.data = [];
		// Extra padding to prevent clipping.
		this.padding = 5;
		// Create an offscreen canvas to pre-render the premium candlesticks.
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		// Dimensions (in CSS pixels) to be set via updateDimensions.
		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		// Store DPR for later use.
		this._dpr = 1;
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
	 * @param {number} totalChartWidth - Full width for the premium panel (in CSS pixels).
	 * @param {number} visibleWidth - Visible width of the premium panel.
	 * @param {number} visibleHeight - Visible height of the premium panel.
	 * @param {number} dpr - Device pixel ratio.
	 */
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		// Store parameters for later updates.
		this._dpr = dpr;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.totalChartWidth = totalChartWidth;
		this.offscreenCanvas.width = totalChartWidth * dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * dpr;
		this.offscreenCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
		this.updatePixelMap();
	}

	/**
	 * Pre-render the premium candlesticks on the offscreen canvas.
	 *
	 * For each data point, the premium is computed as:
	 *   premium = ((close.perp - close.spot) / close.spot) * 100
	 *
	 * Each candlestick is drawn with:
	 *   - open: always 0 (the mid‑line),
	 *   - close: the current premium,
	 *   - low: min(0, premium),
	 *   - high: max(0, premium).
	 *
	 * The y‑mapping function converts a premium percentage to a y coordinate so that:
	 *   - 0 maps to y = padding + visibleHeight/2,
	 *   - +maxPremium maps to y = padding,
	 *   - -maxPremium maps to y = padding + visibleHeight.
	 */
	updatePixelMap() {
		if (!this.data.length) return;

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

		// yMapper: maps a premium value to a y-coordinate.
		const yMapper = (value) => {
			return this.padding + (0.5 - value / (2 * maxPremium)) * this.visibleHeight;
		};

		// Clear the offscreen canvas.
		this.offscreenCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight + 2 * this.padding);

		// Use the same candle width and gap as Chart.js.
		const candleWidth = this.candlestick.options.width;
		const gap = this.candlestick.options.gap || 0;

		// Loop through each data point and render a candlestick.
		for (let i = 0; i < this.data.length; i++) {
			const premium = premiums[i];
			const candle = {
				open: 0,
				close: premium,
				high: Math.max(0, premium),
				low: Math.min(0, premium)
			};
			// Calculate the center x for this candle.
			const xCenter = i * (candleWidth + gap) + candleWidth / 2;
			this.candlestick.render(this.offscreenCtx, xCenter, candle, yMapper, candleWidth);
		}

		// Draw the center dotted line representing 0 premium.
		this.offscreenCtx.save();
		this.offscreenCtx.beginPath();
		this.offscreenCtx.strokeStyle = 'rgba(255,255,255,0.7)';
		this.offscreenCtx.lineWidth = 1;
		this.offscreenCtx.setLineDash([1, 3]);
		const yCenter = yMapper(0);
		this.offscreenCtx.moveTo(0, yCenter);
		this.offscreenCtx.lineTo(this.totalChartWidth, yCenter);
		this.offscreenCtx.stroke();
		this.offscreenCtx.restore();
	}

	/**
	 * Render the visible portion of the offscreen canvas onto the main canvas.
	 *
	 * @param {CanvasRenderingContext2D} ctx - The main canvas context.
	 * @param {number} x - The x position where the premium panel begins.
	 * @param {number} y - The y position where the premium panel begins.
	 * @param {number} panelWidth - The visible width of the premium panel.
	 * @param {number} panelHeight - The visible height of the premium panel.
	 * @param {number} panTimeOffset - The horizontal panning offset (in CSS pixels).
	 * @param {number} dpr - Device pixel ratio.
	 */
	render(ctx, x, y, panelWidth, panelHeight, panTimeOffset, dpr) {
		// Guard against a 0 width/height offscreen canvas.
		if (this.offscreenCanvas.width === 0 || this.offscreenCanvas.height === 0) return;
		if (!this.data.length) return;
		const sx = -panTimeOffset;
		const sy = this.padding;
		ctx.drawImage(
			this.offscreenCanvas,
			sx * dpr,
			sy * dpr,
			panelWidth * dpr,
			panelHeight * dpr,
			x,
			y,
			panelWidth,
			panelHeight
		);
	}
}
