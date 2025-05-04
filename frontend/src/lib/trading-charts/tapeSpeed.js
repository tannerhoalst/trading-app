// TapeSpeed.js
import { Line } from './line.js';

export class TapeSpeed {
	/**
	 * @param {Object} options
	 * @param {string} [options.valueKey='raw']  // the field on your point object which holds the raw tape speed
	 * @param {string} [options.lineColor='#fff']
	 * @param {number} [options.lineWidth=1]
	 */
	constructor(options = {}) {
		this.valueKey = options.valueKey || 'raw';

		this.line = new Line({
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1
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
		this.dpr = window.devicePixelRatio || 1;
	}

	getOrderedData() {
		if (this.size < this.maxDataPoints) return [...this.data];
		const ordered = [];
		for (let i = 0; i < this.size; i++) {
			ordered.push(this.data[(this.head + i) % this.maxDataPoints]);
		}
		return ordered;
	}

	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.dpr = dpr;

		// Resize canvases to device pixels
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// Draw dashed mid-line and full history
		this._drawStaticBackground();
		if (this.size > 0) this.drawFull();
	}

	_drawStaticBackground() {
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

	/**
	 * Simple one-end mapping:
	 *   0      → bottom (y = visibleHeight)
	 *   maxAbs → top    (y = 0)
	 */
	calculatePixelY(value, maxAbs) {
		const clamped = Math.max(0, Math.min(value, maxAbs));
		return this.visibleHeight * (1 - clamped / maxAbs);
	}

	drawFull() {
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		const speeds = ordered.map((pt) => pt[this.valueKey]);
		const maxAbs = Math.max(...speeds, 1);

		const mappings = ordered.map((pt, i) => ({
			x: i * columnWidth,
			y: this.calculatePixelY(pt[this.valueKey], maxAbs)
		}));
		this.lastMapping = mappings[mappings.length - 1] || null;

		const ctx = this.dynamicCtx;
		ctx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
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

	addNewPoint(newPoint) {
		// ring buffer insert
		if (this.size < this.maxDataPoints) {
			this.data.push(newPoint);
			this.size++;
		} else {
			this.data[this.head] = newPoint;
			this.head = (this.head + 1) % this.maxDataPoints;
		}

		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const speeds = this.getOrderedData().map((pt) => pt[this.valueKey]);
		const maxAbs = Math.max(...speeds, 1);

		const raw = newPoint[this.valueKey];
		const x =
			(this.size < this.maxDataPoints ? this.size - 1 : this.maxDataPoints - 1) * columnWidth;
		const y = this.calculatePixelY(raw, maxAbs);
		const mapPt = { x, y };

		// shift left by one column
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

		// draw new segment or dot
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

	updateCurrentPoint(updatedPoint) {
		if (this.size === 0) return;
		const lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;

		this.data[lastIndex] = updatedPoint;
		this.drawFull();
	}

	updateData(dataArray = []) {
		this.data = dataArray.slice(-this.maxDataPoints);
		this.size = this.data.length;
		this.head = 0;
		this.drawFull();
	}

	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset = 0, dpr = this.dpr) {
		this.dpr = dpr;
		if (this.size === 0) return;

		const sx = Math.max(panTimeOffset, 0) * this.dpr;
		const sw = visibleWidth * this.dpr;
		const sh = visibleHeight * this.dpr;

		// draw static background (dashed mid-line)
		ctx.drawImage(this.backgroundCanvas, sx, 0, sw, sh, x, y, visibleWidth, visibleHeight);
		// draw dynamic tape-speed line
		ctx.drawImage(this.dynamicCanvas, sx, 0, sw, sh, x, y, visibleWidth, visibleHeight);
	}
}
