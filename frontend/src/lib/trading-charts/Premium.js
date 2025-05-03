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

		this.data = [];
		this.maxDataPoints = 10080;
		this.head = 0;
		this.size = 0;
		this.lastMapping = null;

		this.dynamicCanvas = document.createElement('canvas');
		this.dynamicCtx = this.dynamicCanvas.getContext('2d');
		this.backgroundCanvas = document.createElement('canvas');
		this.backgroundCtx = this.backgroundCanvas.getContext('2d');

		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this.padding = options.padding !== undefined ? options.padding : 5;
		this.dpr = window.devicePixelRatio || 1;
	}

	getOrderedData() {
		if (this.size < this.maxDataPoints) {
			return [...this.data];
		}
		const ordered = [];
		for (let i = 0; i < this.size; i++) {
			ordered.push(this.data[(this.head + i) % this.maxDataPoints]);
		}
		return ordered;
	}

	calculatePixelY(value, maxAbs) {
		const midY = this.padding + this.visibleHeight / 2;
		return midY - (value / maxAbs) * (this.visibleHeight / 2);
	}

	getMidY() {
		return this.padding + this.visibleHeight / 2;
	}

	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.dpr = dpr;

		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.initializeStaticBackground();
		if (this.size > 0) {
			this.updatePixelMapFull();
		}
	}

	initializeStaticBackground() {
		const ctx = this.backgroundCtx;
		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		ctx.save();
		ctx.beginPath();
		ctx.strokeStyle = 'rgba(255,255,255,0.7)';
		ctx.lineWidth = 1;
		ctx.setLineDash([1, 3]);
		const midY = this.getMidY();
		ctx.moveTo(0, midY);
		ctx.lineTo(this.totalChartWidth, midY);
		ctx.stroke();
		ctx.restore();
	}

	updatePixelMapFull() {
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const rawValues = ordered.map((pt) => pt.raw);
		const maxAbs = Math.max(...rawValues.map((v) => Math.abs(v)), 1);
		const candleWidth = this.candlestick.options.width;

		const ctx = this.dynamicCtx;
		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);

		const mappings = ordered.map((pt, i) => {
			const x = i * columnWidth;
			const y = this.calculatePixelY(pt.raw, maxAbs);
			const candle =
				pt.raw >= 0
					? { open: this.getMidY(), close: y, high: this.getMidY(), low: y }
					: { open: this.getMidY(), close: y, high: y, low: this.getMidY() };
			return { x, candle };
		});

		mappings.forEach(({ x, candle }) => {
			const xCenter = x + candleWidth / 2;
			this.candlestick.render(this.dynamicCtx, xCenter, candle, (y) => y, candleWidth);
		});

		this.lastMapping = mappings[mappings.length - 1] || null;
	}

	updatePixelMapNewPoint(mapping) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const candleWidth = this.candlestick.options.width;

		this.dynamicCtx.drawImage(
			this.dynamicCanvas,
			columnWidth * this.dpr,
			0,
			(this.totalChartWidth - columnWidth) * this.dpr,
			this.visibleHeight * this.dpr,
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

		const x = this.totalChartWidth - columnWidth;
		const xCenter = x + candleWidth / 2;
		this.candlestick.render(this.dynamicCtx, xCenter, mapping.candle, (y) => y, candleWidth);
		this.lastMapping = mapping;
	}

	newPremium(point) {
		const raw = point.raw ?? point.premium?.raw;
		if (raw == null) {
			console.warn('Premium.newPremium got no raw:', point);
			return;
		}
		const entry = { time: point.time, raw };

		if (this.size < this.maxDataPoints) {
			this.data.push(entry);
			this.size++;
		} else {
			this.data[this.head] = entry;
			this.head = (this.head + 1) % this.maxDataPoints;
		}

		if (this.size === this.maxDataPoints && this.head === 0) {
			this.updatePixelMapFull();
			return;
		}

		const ordered = this.getOrderedData();
		const rawVals = ordered.map((pt) => pt.raw);
		const maxAbs = Math.max(...rawVals.map((v) => Math.abs(v)), 1);
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const candleWidth = this.candlestick.options.width;

		const x =
			this.size < this.maxDataPoints
				? (this.size - 1) * columnWidth
				: this.totalChartWidth - columnWidth;
		const y = this.calculatePixelY(entry.raw, maxAbs);
		const candle =
			entry.raw >= 0
				? { open: this.getMidY(), close: y, high: this.getMidY(), low: y }
				: { open: this.getMidY(), close: y, high: y, low: this.getMidY() };
		const mapping = { x, candle };

		if (this.size < this.maxDataPoints) {
			const xCenter = x + candleWidth / 2;
			this.candlestick.render(this.dynamicCtx, xCenter, candle, (y) => y, candleWidth);
			this.lastMapping = mapping;
		} else {
			this.updatePixelMapNewPoint(mapping);
		}
	}

	updatePremium(point) {
		if (this.size === 0) return;
		const raw = point.raw ?? point.premium?.raw;
		if (raw == null) return;
		const entry = { time: point.time, raw };
		const lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIndex] = entry;
	}

	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset = 0, dpr = this.dpr) {
		this.dpr = dpr;
		if (this.size === 0) return;

		const sx = Math.max(panTimeOffset, 0) * this.dpr;
		const sy = 0;
		const sw = visibleWidth * this.dpr;
		const sh = visibleHeight * this.dpr;

		// static midline slice
		ctx.drawImage(this.backgroundCanvas, sx, sy, sw, sh, x, y, visibleWidth, visibleHeight);

		// dynamic candles slice
		ctx.drawImage(this.dynamicCanvas, sx, sy, sw, sh, x, y, visibleWidth, visibleHeight);
	}

	updateData(dataArray = []) {
		const slice = dataArray.slice(-this.maxDataPoints);
		this.data = slice.map((pt) => ({ time: pt.time, raw: pt.raw ?? pt.premium?.raw ?? 0 }));
		this.size = this.data.length;
		this.head = 0;
		this.updatePixelMapFull();
	}
}
