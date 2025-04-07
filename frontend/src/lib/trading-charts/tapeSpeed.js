import { Line } from './line.js';

export class TapeSpeed {
	constructor(options = {}) {
		this.line = new Line({
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1,
			dashPattern: options.dashPattern || []
		});

		this.data = []; // [{ time, tape: { relative_tape_speed } }]
		this.padding = 5;
		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');

		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this.dpr = window.devicePixelRatio || 1;

		this.mappedPoints = [];
		this.pixelMapDirty = true;
	}

	updateData(data) {
		this.data = data;
		this.pixelMapDirty = true;
	}

	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.dpr = dpr;

		this.offscreenCanvas.width = totalChartWidth * dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * dpr;
		this.offscreenCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		this.pixelMapDirty = true;
	}

	updatePixelMap() {
		if (!this.data.length) return;

		// Prepare times and relative tape speeds
		const times = this.data.map((d) => d.time);
		const values = this.data.map((d) => d.tape?.relative_tape_speed ?? 0);

		const minTime = Math.min(...times);
		const maxTime = Math.max(...times);
		const minValue = Math.min(...values);
		const maxValue = Math.max(...values);
		const valueRange = maxValue - minValue || 1;
		const xScale = this.totalChartWidth / (maxTime - minTime || 1);

		this.mappedPoints = this.data.map((point) => {
			const time = point.time;
			const value = point.tape?.relative_tape_speed ?? 0;
			const x = (time - minTime) * xScale;
			const y =
				this.padding + this.visibleHeight - ((value - minValue) / valueRange) * this.visibleHeight;
			return { x, y };
		});

		this.offscreenCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight + 2 * this.padding);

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

		// Midline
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

		this.pixelMapDirty = false;
	}

	render(ctx, x, y, visibleWidth, visibleHeight, panTimeOffset, dpr) {
		if (!this.data.length) return;
		if (this.pixelMapDirty) {
			this.updatePixelMap();
		}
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
