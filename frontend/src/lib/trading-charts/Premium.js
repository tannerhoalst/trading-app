import { Candlestick } from './candlestick.js';

export class Premium {
	constructor(options = {}) {
		this.candlestick = new Candlestick({
			upColor: options.upColor || '#651319',
			downColor: options.downColor || '#196513',
			borderUpColor: options.borderUpColor || '#651319',
			borderDownColor: options.borderDownColor || '#196513',
			wickUpColor: options.wickUpColor || '#651319',
			wickDownColor: options.wickDownColor || '#196513',
			width: options.barWidth || 1,
			gap: options.gap !== undefined ? options.gap : 0
		});

		this.data = []; // Each item: { time, relative_premium }
		this.padding = 5;

		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');

		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this._dpr = 1;
	}

	updateData(data) {
		this.data = data.sort((a, b) => a.time - b.time);
		this.updatePixelMap();
	}

	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this._dpr = dpr;
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;

		this.offscreenCanvas.width = totalChartWidth * dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * dpr;
		this.offscreenCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.updatePixelMap();
	}

	updatePixelMap() {
		if (!this.data.length) return;

		const ctx = this.offscreenCtx;
		const candleWidth = this.candlestick.options.width;
		const gap = this.candlestick.options.gap || 0;
		const yCenter = this.padding + this.visibleHeight / 2;

		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight + 2 * this.padding);

		// yMapper: map from 0–100 to screen space (0 = bottom, 100 = top, 50 = center)
		const yMapper = (relative) => {
			return yCenter - ((relative - 50) / 50) * (this.visibleHeight / 2);
		};

		for (let i = 0; i < this.data.length; i++) {
			const { relative_premium } = this.data[i];
			const close = yMapper(relative_premium);
			const open = yCenter;

			const candle = {
				open,
				close,
				high: Math.min(open, close),
				low: Math.max(open, close)
			};

			const xCenter = i * (candleWidth + gap) + candleWidth / 2;
			this.candlestick.render(ctx, xCenter, candle, (y) => y, candleWidth);
		}
	}

	render(ctx, x, y, panelWidth, panelHeight, panTimeOffset, dpr) {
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
