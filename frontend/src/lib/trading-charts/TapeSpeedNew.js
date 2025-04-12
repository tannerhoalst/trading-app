import { Line } from './line.js';

export class TapeSpeed {
	constructor(options = {}) {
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
			this.drawFull();
		}
	}

	initializeStaticBackground() {
		this.backgroundCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		this.backgroundCtx.save();
		this.backgroundCtx.beginPath();
		this.backgroundCtx.strokeStyle = 'rgba(255,255,255,0.7)';
		this.backgroundCtx.lineWidth = 1;
		this.backgroundCtx.setLineDash([1, 3]);
		const yCenter = this.visibleHeight / 2;
		this.backgroundCtx.moveTo(0, yCenter);
		this.backgroundCtx.lineTo(this.totalChartWidth, yCenter);
		this.backgroundCtx.stroke();
		this.backgroundCtx.restore();
	}

	drawFull() {
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		const mappings = [];
		for (let i = 0; i < ordered.length; i++) {
			const x = i * columnWidth;
			const y = ordered[i].oi.y;
			mappings.push({ x, y });
		}
		this.lastMapping = mappings[mappings.length - 1] || null;

		this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		if (mappings.length > 0) {
			this.dynamicCtx.save();
			this.dynamicCtx.beginPath();
			this.dynamicCtx.moveTo(mappings[0].x, mappings[0].y);
			for (let i = 1; i < mappings.length; i++) {
				this.dynamicCtx.lineTo(mappings[i].x, mappings[i].y);
			}
			this.dynamicCtx.strokeStyle = this.line.options.lineColor;
			this.dynamicCtx.lineWidth = this.line.options.lineWidth;
			this.dynamicCtx.stroke();
			this.dynamicCtx.restore();
		}
	}

	addNewPoint(newPoint) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const y = newPoint.oi.y;

		if (this.size === 0) {
			this.data.push(newPoint);
			this.size++;
			const mapping = { x: 0, y };
			this.lastMapping = mapping;

			this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
			this.dynamicCtx.save();
			this.dynamicCtx.beginPath();
			this.dynamicCtx.arc(mapping.x, mapping.y, 1, 0, Math.PI * 2);
			this.dynamicCtx.fillStyle = this.line.options.lineColor;
			this.dynamicCtx.fill();
			this.dynamicCtx.restore();
			return;
		}

		if (this.size < this.maxDataPoints) {
			this.data.push(newPoint);
			this.size++;
		} else {
			this.data[this.head] = newPoint;
			this.head = (this.head + 1) % this.maxDataPoints;
		}

		const mapping = {
			x: (this.size < this.maxDataPoints ? this.size - 1 : this.maxDataPoints - 1) * columnWidth,
			y: y
		};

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
		this.dynamicCtx.save();
		this.dynamicCtx.beginPath();
		this.dynamicCtx.moveTo(this.lastMapping.x, this.lastMapping.y);
		this.dynamicCtx.lineTo(mapping.x, mapping.y);
		this.dynamicCtx.strokeStyle = this.line.options.lineColor;
		this.dynamicCtx.lineWidth = this.line.options.lineWidth;
		this.dynamicCtx.stroke();
		this.dynamicCtx.restore();

		this.lastMapping = mapping;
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

	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset, dpr) {
		if (this.size === 0) return;
		const sx = Math.max(panTimeOffset, 0);
		ctx.drawImage(
			this.backgroundCanvas,
			sx * dpr,
			0,
			visibleWidth * dpr,
			visibleHeight * dpr,
			x,
			y,
			visibleWidth,
			visibleHeight
		);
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
