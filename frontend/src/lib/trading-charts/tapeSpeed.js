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

		// resize offscreen canvases
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// draw midline and full history if present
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

	calculatePixelY(value, maxAbs) {
		const midY = this.visibleHeight / 2;
		return midY - (value / maxAbs) * midY;
	}

	drawFull() {
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		const speeds = ordered.map((pt) => pt[this.valueKey]);
		const maxAbs = Math.max(...speeds.map(Math.abs), 1);

		const mappings = ordered.map((pt, i) => {
			const raw = pt[this.valueKey];
			return {
				x: i * columnWidth,
				y: this.calculatePixelY(raw, maxAbs)
			};
		});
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
		const ordered = this.getOrderedData();
		const speeds = ordered.map((pt) => pt[this.valueKey]);
		const maxAbs = Math.max(...speeds.map(Math.abs), 1);

		const raw = newPoint[this.valueKey];
		const x =
			(this.size < this.maxDataPoints ? this.size - 1 : this.maxDataPoints - 1) * columnWidth;
		const y = this.calculatePixelY(raw, maxAbs);
		const mapPt = { x, y };

		// shift canvas left by one column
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

		// draw segment or dot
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
		// update dpr if passed explicitly
		this.dpr = dpr;

		if (this.size === 0) return;

		const sx = Math.max(panTimeOffset, 0);
		const sw = visibleWidth * this.dpr;
		const sh = visibleHeight * this.dpr;

		// draw static background slice
		ctx.drawImage(
			this.backgroundCanvas,
			sx * this.dpr,
			0,
			sw,
			sh,
			x,
			y,
			visibleWidth,
			visibleHeight
		);
		// draw dynamic line slice
		ctx.drawImage(this.dynamicCanvas, sx * this.dpr, 0, sw, sh, x, y, visibleWidth, visibleHeight);
	}
}
