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

		// Data storage (circular buffer)
		this.data = []; // Each item: { time, relative_premium }
		this.maxDataPoints = 10080;
		this.head = 0;
		this.size = 0;
		this.lastMapping = null; // { x, candle } from last drawn data point

		// Two offscreen canvases (dynamic and background)
		this.dynamicCanvas = document.createElement('canvas');
		this.dynamicCtx = this.dynamicCanvas.getContext('2d');

		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this.padding = options.padding !== undefined ? options.padding : 5;
		this._dpr = window.devicePixelRatio || 1;

		this.cachedMaxPremium = null;
		this.premiumScale = null; // pixels per premium unit (such that max premium reaches visibleHeight/2)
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

	// Computes the maximum absolute premium and the scaling factor.
	// We reserve half the available height for the maximum premium.
	computeYScaling() {
		const ordered = this.getOrderedData();
		let maxPremium = 0;
		for (const d of ordered) {
			const p = Math.abs(d.relative_premium) || 0;
			if (p > maxPremium) maxPremium = p;
		}
		// avoid division by zero
		if (maxPremium <= 0) maxPremium = 1;
		// Scale: maximum premium fills half the visible height
		const scale = this.visibleHeight / 2 / maxPremium;
		this.cachedMaxPremium = maxPremium;
		this.premiumScale = scale;
		// The midline (where the candle originates) is defined as:
		const midY = this.padding + this.visibleHeight / 2;
		return { midY, scale, maxPremium };
	}

	// Update canvas dimensions and initialize the static background (midline)
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this._dpr = dpr;

		// Setup dynamic canvas
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// Setup background canvas and draw static elements
		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		if (this.size > 0) {
			this.updatePixelMapFull();
		}
	}

	// Full re-draw of the premium “pixel map” by looping through each data point.
	updatePixelMapFull() {
		const ordered = this.getOrderedData();
		const candleWidth = this.candlestick.options.width;
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const { midY, scale } = this.computeYScaling();

		// Clear the dynamic canvas before redrawing.
		this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);

		// Build mappings for each data point
		const mappings = [];
		for (let i = 0; i < ordered.length; i++) {
			const dataPoint = ordered[i];
			const x = i * columnWidth;
			const premium = dataPoint.relative_premium;
			const height = Math.abs(premium) * scale;
			let candle;
			if (premium > 0) {
				// For positive premium (spot > perps) draw the candle below the midline.
				// Open is at the midline; close is lower.
				candle = {
					open: midY,
					close: midY + height,
					high: midY,
					low: midY + height
				};
			} else {
				// For negative premium draw the candle above the midline.
				candle = {
					open: midY,
					close: midY - height,
					high: midY - height,
					low: midY
				};
			}
			mappings.push({ x, candle });
		}

		// Render each candle on the dynamic canvas.
		for (let i = 0; i < mappings.length; i++) {
			const { x, candle } = mappings[i];
			// Center the candle within its column.
			const xCenter = x + candleWidth / 2;
			this.candlestick.render(this.dynamicCtx, xCenter, candle, (y) => y, candleWidth);
		}

		this.lastMapping = mappings[mappings.length - 1] || null;
	}

	// Only update the dynamic canvas by shifting left and drawing the new candle.
	updatePixelMapNewPoint(newMapping) {
		const candleWidth = this.candlestick.options.width;
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		// Shift (scroll) the existing canvas left by one column width.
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

		// Clear the newly exposed rightmost column.
		this.dynamicCtx.clearRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);

		// Render the new candle in that column.
		if (this.lastMapping) {
			const x = this.totalChartWidth - columnWidth;
			const xCenter = x + candleWidth / 2;
			this.candlestick.render(this.dynamicCtx, xCenter, newMapping.candle, (y) => y, candleWidth);
		}
		this.lastMapping = newMapping;
	}

	// Handles a new premium data point.
	newPremium(newPoint) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const premiumValue = newPoint.relative_premium;
		let performFullUpdate = false;

		if (this.size === 0) {
			this.data.push(newPoint);
			this.size++;
			this.cachedMaxPremium = Math.abs(premiumValue);
			const { midY, scale } = this.computeYScaling();
			const height = Math.abs(premiumValue) * scale;
			let candle;
			if (premiumValue > 0) {
				candle = { open: midY, close: midY + height, high: midY, low: midY + height };
			} else {
				candle = { open: midY, close: midY - height, high: midY - height, low: midY };
			}
			const mapping = { x: 0, candle };
			this.lastMapping = mapping;

			this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
			const candleWidth = this.candlestick.options.width;
			// Draw the first candle.
			this.candlestick.render(this.dynamicCtx, candleWidth / 2, candle, (y) => y, candleWidth);
			return;
		} else if (Math.abs(premiumValue) > this.cachedMaxPremium) {
			// If the new premium exceeds our current maximum, do a full update.
			performFullUpdate = true;
		}

		if (this.size < this.maxDataPoints) {
			this.data.push(newPoint);
			this.size++;
			if (performFullUpdate) {
				this.updatePixelMapFull();
			} else {
				const { midY, scale } = this.computeYScaling();
				const height = Math.abs(premiumValue) * scale;
				let candle;
				if (premiumValue > 0) {
					candle = { open: midY, close: midY + height, high: midY, low: midY + height };
				} else {
					candle = { open: midY, close: midY - height, high: midY - height, low: midY };
				}
				const mapping = {
					x: (this.size - 1) * (this.totalChartWidth / this.maxDataPoints),
					candle
				};

				// Render new candle onto the dynamic canvas.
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
			// If the buffer is full, use circular buffer logic.
			this.data[this.head] = newPoint;
			const { midY, scale } = this.computeYScaling();
			const height = Math.abs(premiumValue) * scale;
			let candle;
			if (premiumValue > 0) {
				candle = { open: midY, close: midY + height, high: midY, low: midY + height };
			} else {
				candle = { open: midY, close: midY - height, high: midY - height, low: midY };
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

	// Updates the latest premium data point.
	updatePremium(updatedPoint) {
		if (this.size === 0) return;
		let lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIndex] = updatedPoint;
		const premiumValue = updatedPoint.relative_premium;

		if (Math.abs(premiumValue) > this.cachedMaxPremium) {
			this.updatePixelMapFull();
		} else {
			const columnWidth = this.totalChartWidth / this.maxDataPoints;
			const { midY, scale } = this.computeYScaling();
			const height = Math.abs(premiumValue) * scale;
			let candle;
			if (premiumValue > 0) {
				candle = { open: midY, close: midY + height, high: midY, low: midY + height };
			} else {
				candle = { open: midY, close: midY - height, high: midY - height, low: midY };
			}
			// Clear the area for the updated candle.
			this.dynamicCtx.clearRect(
				this.totalChartWidth - columnWidth,
				0,
				columnWidth,
				this.visibleHeight
			);
			this.dynamicCtx.save();
			const candleWidth = this.candlestick.options.width;
			const xCenter =
				(this.size < this.maxDataPoints
					? (this.size - 1) * columnWidth
					: this.totalChartWidth - columnWidth) +
				candleWidth / 2;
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
	}

	// Renders the indicator onto a target canvas context.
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
