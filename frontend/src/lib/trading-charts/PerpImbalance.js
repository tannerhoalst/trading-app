import { Line } from './line.js';

export class PerpImbalance {
	constructor(options = {}) {
		// line renderer for open-interest-based line
		this.line = new Line({
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1
		});

		// keys for background (perp imbalance) and line (open interest)
		this.imbKey = options.imbKey || 'imb';
		this.oiKey = options.oiKey || 'oi';

		// circular buffer
		this.data = [];
		this.maxDataPoints = options.maxDataPoints || 10080;
		this.head = 0;
		this.size = 0;
		this.lastMapping = null;

		// offscreen canvases
		this.backgroundCanvas = document.createElement('canvas');
		this.backgroundCtx = this.backgroundCanvas.getContext('2d');
		this.dynamicCanvas = document.createElement('canvas');
		this.dynamicCtx = this.dynamicCanvas.getContext('2d');

		this.padding = options.padding !== undefined ? options.padding : 5;
		this.dpr = window.devicePixelRatio || 1;
		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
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

	// map a value to pixel Y around center
	calculatePixelY(value, maxAbs) {
		const midY = this.visibleHeight / 2;
		return midY - (value / maxAbs) * midY;
	}

	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.dpr = dpr;

		// background canvas (static midline)
		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// dynamic canvas (background color + line)
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.initializeStaticBackground();
		if (this.size > 0) this.drawFull();
	}

	initializeStaticBackground() {
		const ctx = this.backgroundCtx;
		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		ctx.save();
		ctx.beginPath();
		ctx.strokeStyle = 'rgba(255,255,255,0.7)';
		ctx.lineWidth = 1;
		ctx.setLineDash([1, 3]);
		const midY = this.visibleHeight / 2;
		ctx.moveTo(0, midY);
		ctx.lineTo(this.totalChartWidth, midY);
		ctx.stroke();
		ctx.restore();
	}

	// redraw entire dynamic canvas
	drawFull() {
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		const ctx = this.dynamicCtx;
		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);

		// fill background based on perp imbalance (imb)
		ordered.forEach((pt, i) => {
			const imb = pt[this.imbKey];
			const color = this.getRelativeColor(imb);
			const x = i * columnWidth;
			ctx.fillStyle = color;
			ctx.fillRect(x, 0, columnWidth, this.visibleHeight);
		});

		// build line mappings based on open interest (oi)
		const valuesOi = ordered.map((pt) => pt[this.oiKey]);
		const maxAbsOi = Math.max(...valuesOi.map((v) => Math.abs(v)), 1);
		const mappings = ordered.map((pt, i) => ({
			x: i * columnWidth,
			y: this.calculatePixelY(pt[this.oiKey], maxAbsOi)
		}));

		this.lastMapping = mappings[mappings.length - 1] || null;
		if (!mappings.length) return;

		ctx.save();
		ctx.beginPath();
		ctx.moveTo(mappings[0].x, mappings[0].y);
		for (let i = 1; i < mappings.length; i++) {
			ctx.lineTo(mappings[i].x, mappings[i].y);
		}
		ctx.strokeStyle = this.line.options.lineColor;
		ctx.lineWidth = this.line.options.lineWidth;
		ctx.stroke();
		ctx.restore();
	}

	addNewPoint(point) {
		const imb = point[this.imbKey] ?? point.imb;
		const oi = point[this.oiKey] ?? point.oi;
		if (imb == null || oi == null) {
			console.warn('PerpImbalance missing imb or oi:', point);
			return;
		}
		const entry = { time: point.time, imb, oi };

		// ring buffer insert
		if (this.size < this.maxDataPoints) {
			this.data.push(entry);
			this.size++;
		} else {
			this.data[this.head] = entry;
			this.head = (this.head + 1) % this.maxDataPoints;
		}

		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		// shift canvas left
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

		// clear and fill new column background
		this.dynamicCtx.clearRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);
		const color = this.getRelativeColor(imb);
		this.dynamicCtx.fillStyle = color;
		this.dynamicCtx.fillRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);

		// draw new line segment based on oi
		const ordered = this.getOrderedData();
		const valuesOi = ordered.map((pt) => pt.oi);
		const maxAbsOi = Math.max(...valuesOi.map((v) => Math.abs(v)), 1);
		const x =
			this.size < this.maxDataPoints
				? (this.size - 1) * columnWidth
				: (this.maxDataPoints - 1) * columnWidth;
		const y = this.calculatePixelY(oi, maxAbsOi);
		const mapPt = { x, y };

		const ctx = this.dynamicCtx;
		ctx.save();
		if (this.lastMapping) {
			ctx.beginPath();
			ctx.moveTo(this.lastMapping.x, this.lastMapping.y);
			ctx.lineTo(mapPt.x, mapPt.y);
			ctx.strokeStyle = this.line.options.lineColor;
			ctx.lineWidth = this.line.options.lineWidth;
			ctx.stroke();
		} else {
			ctx.beginPath();
			ctx.arc(mapPt.x, mapPt.y, 1, 0, Math.PI * 2);
			ctx.fillStyle = this.line.options.lineColor;
			ctx.fill();
		}
		ctx.restore();

		this.lastMapping = mapPt;
	}

	updatePoint(point) {
		if (this.size === 0) return;
		const imb = point[this.imbKey] ?? point.imb;
		const oi = point[this.oiKey] ?? point.oi;
		if (imb == null || oi == null) return;

		const lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIndex] = { time: point.time, imb, oi };
		this.drawFull();
	}

	updateData(dataArray = []) {
		const slice = dataArray.slice(-this.maxDataPoints);
		this.data = slice.map((pt) => ({
			time: pt.time,
			imb: pt[this.imbKey] ?? pt.imb ?? 0,
			oi: pt[this.oiKey] ?? pt.oi ?? 0
		}));
		this.size = this.data.length;
		this.head = 0;
		this.drawFull();
	}

	parabolicTransform(x) {
		return x * x;
	}

	getRelativeColor(relative) {
		const clamped = Math.max(-1, Math.min(1, relative));
		const opacity = this.parabolicTransform(Math.abs(clamped));
		if (clamped > 0) {
			return `rgba(255, 0, 0, ${opacity})`;
		} else if (clamped < 0) {
			return `rgba(0, 255, 255, ${opacity})`;
		}
		return 'rgba(0, 0, 0, 0)';
	}

	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset = 0, dpr) {
		if (dpr != null) this.dpr = dpr;
		if (this.size === 0) return;

		const sx = Math.max(panTimeOffset, 0) * this.dpr;
		const sy = 0;
		const sw = visibleWidth * this.dpr;
		const sh = visibleHeight * this.dpr;

		// draw background midline
		ctx.drawImage(this.backgroundCanvas, sx, sy, sw, sh, x, y, visibleWidth, visibleHeight);
		// draw dynamic canvas (background + line)
		ctx.drawImage(this.dynamicCanvas, sx, sy, sw, sh, x, y, visibleWidth, visibleHeight);
	}
}
