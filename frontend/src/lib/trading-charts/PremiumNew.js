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

		// Circular buffer for data
		this.data = []; // Each item: { time, premium: { raw, relative, y } }
		this.maxDataPoints = 10080;
		this.head = 0;
		this.size = 0;
		this.lastMapping = null; // { x, candle } from last drawn data point

		// Offscreen canvases: dynamic (frequently redrawn) and background (static elements)
		this.dynamicCanvas = document.createElement('canvas');
		this.dynamicCtx = this.dynamicCanvas.getContext('2d');
		this.backgroundCanvas = document.createElement('canvas');
		this.backgroundCtx = this.backgroundCanvas.getContext('2d');

		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this.padding = options.padding !== undefined ? options.padding : 5;
		this._dpr = window.devicePixelRatio || 1;

		// Cached maximum (using raw values) if you still want to trigger full redraws.
		this.cachedMaxPremium = null;
	}

	// Returns the array of data points in the proper order.
	getOrderedData() {
		const ordered = [];
		if (this.size < this.maxDataPoints) {
			ordered.push(...this.data);
		} else {
			for (let i = 0; i < this.size; i++) {
				const index = (this.head + i) % this.maxDataPoints;
				ordered.push(this.data[index]);
			}
		}
		return ordered;
	}

	// In this updated version we no longer compute a scaling factor on the fly.
	// Instead, we assume that the backend has computed premium.y correctly.
	// We only need the midline for drawing the candlestick.
	getMidY() {
		return this.padding + this.visibleHeight / 2;
	}

	// Update canvas dimensions and initialize static background elements.
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this._dpr = dpr;

		// Setup dynamic canvas
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// Setup background canvas and draw static elements (e.g., the midline)
		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
		this.initializeStaticBackground();

		if (this.size > 0) {
			this.updatePixelMapFull();
		}
	}

	// Draws a static background (for example, a midline).
	initializeStaticBackground() {
		this.backgroundCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		this.backgroundCtx.save();
		this.backgroundCtx.beginPath();
		this.backgroundCtx.strokeStyle = 'rgba(255,255,255,0.7)';
		this.backgroundCtx.lineWidth = 1;
		this.backgroundCtx.setLineDash([1, 3]);
		const midY = this.getMidY();
		this.backgroundCtx.moveTo(0, midY);
		this.backgroundCtx.lineTo(this.totalChartWidth, midY);
		this.backgroundCtx.stroke();
		this.backgroundCtx.restore();
	}

	// Performs a full redraw of the premium pixel map.
	updatePixelMapFull() {
		const ordered = this.getOrderedData();
		const candleWidth = this.candlestick.options.width;
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const midY = this.getMidY();

		this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		const mappings = [];
		for (let i = 0; i < ordered.length; i++) {
			const dataPoint = ordered[i];
			const x = i * columnWidth;
			// Use the precomputed y value.
			const y = dataPoint.premium.y;
			// Decide candle parameters based on the premium direction.
			let candle;
			if (dataPoint.premium.raw > 0) {
				// Positive premium: candle extends down from midline.
				candle = { open: midY, close: y, high: midY, low: y };
			} else {
				// Negative premium: candle extends up from midline.
				candle = { open: midY, close: y, high: y, low: midY };
			}
			mappings.push({ x, candle });
		}

		// Render every candle on the dynamic canvas.
		for (let i = 0; i < mappings.length; i++) {
			const { x, candle } = mappings[i];
			// Center the candle within its column.
			const xCenter = x + candleWidth / 2;
			// The render function uses an identity mapping since y is already in pixel space.
			this.candlestick.render(this.dynamicCtx, xCenter, candle, (y) => y, candleWidth);
		}

		this.lastMapping = mappings[mappings.length - 1] || null;
	}

	// Shifts the existing drawing and draws the new candle.
	updatePixelMapNewPoint(newMapping) {
		const candleWidth = this.candlestick.options.width;
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		this.dynamicCtx.drawImage(
			this.dynamicCanvas,
			columnWidth * this._dpr,
			0,
			(this.totalChartWidth - columnWidth) * this._dpr,
			this.visibleHeight * this._dpr,
			0,
			0,
			this.totalChartWidth - columnWidth,
			this.visibleHeight
		);

		this.dynamicCtx.clearRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);

		if (this.lastMapping) {
			const x = this.totalChartWidth - columnWidth;
			const xCenter = x + candleWidth / 2;
			this.candlestick.render(this.dynamicCtx, xCenter, newMapping.candle, (y) => y, candleWidth);
		}
		this.lastMapping = newMapping;
	}

	// Inserts a new premium data point.
	newPremium(newPoint) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const premiumValue = newPoint.premium.raw;
		let performFullUpdate = false;

		if (this.size === 0) {
			this.data.push(newPoint);
			this.size++;
			this.cachedMaxPremium = Math.abs(premiumValue);
			const midY = this.getMidY();
			// Determine candle based on the premium direction.
			let candle;
			if (premiumValue > 0) {
				candle = { open: midY, close: newPoint.premium.y, high: midY, low: newPoint.premium.y };
			} else {
				candle = { open: midY, close: newPoint.premium.y, high: newPoint.premium.y, low: midY };
			}
			const mapping = { x: 0, candle };
			this.lastMapping = mapping;

			this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
			const candleWidth = this.candlestick.options.width;
			this.candlestick.render(this.dynamicCtx, candleWidth / 2, candle, (y) => y, candleWidth);
			return;
		} else if (Math.abs(premiumValue) > this.cachedMaxPremium) {
			// If new premium exceeds cached maximum, perform a full update.
			performFullUpdate = true;
		}

		if (this.size < this.maxDataPoints) {
			this.data.push(newPoint);
			this.size++;
			if (performFullUpdate) {
				this.updatePixelMapFull();
				return;
			} else {
				const midY = this.getMidY();
				let candle;
				if (premiumValue > 0) {
					candle = { open: midY, close: newPoint.premium.y, high: midY, low: newPoint.premium.y };
				} else {
					candle = { open: midY, close: newPoint.premium.y, high: newPoint.premium.y, low: midY };
				}
				const mapping = {
					x: (this.size - 1) * columnWidth,
					candle
				};
				const candleWidth = this.candlestick.options.width;
				this.candlestick.render(
					this.dynamicCtx,
					mapping.x + candleWidth / 2,
					candle,
					(y) => y,
					candleWidth
				);
				this.lastMapping = mapping;
			}
		} else {
			// Circular buffer logic for a full buffer.
			this.data[this.head] = newPoint;
			const midY = this.getMidY();
			let candle;
			if (premiumValue > 0) {
				candle = { open: midY, close: newPoint.premium.y, high: midY, low: newPoint.premium.y };
			} else {
				candle = { open: midY, close: newPoint.premium.y, high: newPoint.premium.y, low: midY };
			}
			const mapping = {
				x: this.totalChartWidth - this.totalChartWidth / this.maxDataPoints,
				candle
			};
			this.head = (this.head + 1) % this.maxDataPoints;
			if (performFullUpdate) {
				this.updatePixelMapFull();
			} else {
				this.updatePixelMapNewPoint(mapping);
			}
		}
	}

	// Updates the most recent premium data point.
	updatePremium(updatedPoint) {
		if (this.size === 0) return;
		let lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIndex] = updatedPoint;
		const premiumValue = updatedPoint.premium.raw;
		const midY = this.getMidY();
		let candle;
		if (premiumValue > 0) {
			candle = {
				open: midY,
				close: updatedPoint.premium.y,
				high: midY,
				low: updatedPoint.premium.y
			};
		} else {
			candle = {
				open: midY,
				close: updatedPoint.premium.y,
				high: updatedPoint.premium.y,
				low: midY
			};
		}
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const candleWidth = this.candlestick.options.width;
		const xCenter =
			(this.size < this.maxDataPoints
				? (this.size - 1) * columnWidth
				: this.totalChartWidth - columnWidth) +
			candleWidth / 2;
		this.dynamicCtx.clearRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);
		this.dynamicCtx.save();
		this.candlestick.render(this.dynamicCtx, xCenter, candle, (y) => y, candleWidth);
		this.dynamicCtx.restore();
		this.lastMapping = {
			x:
				this.size < this.maxDataPoints
					? (this.size - 1) * columnWidth
					: this.totalChartWidth - columnWidth,
			candle
		};
	}

	// Renders the dynamic canvas (which includes the premium candlesticks)
	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset, dpr) {
		if (this.size === 0) return;
		const sx = Math.max(panTimeOffset, 0);
		ctx.drawImage(
			this.dynamicCanvas,
			sx * dpr,
			0,
			visibleWidth * dpr,
			visibleHeight * dpr,
			x,
			y,
			visibleWidth,
			visibleHeight
		);
	}
}
