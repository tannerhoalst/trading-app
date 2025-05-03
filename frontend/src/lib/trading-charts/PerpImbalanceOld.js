export class PerpImbalance {
	constructor(options = {}) {
		this.options = {
			barWidth: options.barWidth || 1,
			gap: options.gap !== undefined ? options.gap : 0
		};

		this.offscreenCanvas = document.createElement('canvas');
		this.offscreenCtx = this.offscreenCanvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;
		this.padding = 5;

		this.width = 0;
		this.height = 0;
		this.data = [];

		this.pixelMapDirty = true;
	}

	updateData(data) {
		this.data = data;
		this.pixelMapDirty = true;
	}

	updateDimensions(visibleWidth, visibleHeight) {
		this.height = visibleHeight;
		const totalChartWidth =
			this.data.length > 0
				? this.data.length * (this.options.barWidth + this.options.gap)
				: visibleWidth;

		this.width = visibleWidth;

		this.offscreenCanvas.width = totalChartWidth * this.dpr;
		this.offscreenCanvas.height = (visibleHeight + 2 * this.padding) * this.dpr;
		this.offscreenCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);

		this.pixelMapDirty = true;
	}

	updatePixelMap() {
		const ctx = this.offscreenCtx;
		const barWidth = this.options.barWidth;
		const gap = this.options.gap;
		const totalChartWidth = this.data.length > 0 ? this.data.length * (barWidth + gap) : this.width;

		ctx.clearRect(0, 0, totalChartWidth, this.height + 2 * this.padding);

		if (!this.data.length) {
			this.pixelMapDirty = false;
			return;
		}

		for (let i = 0; i < this.data.length; i++) {
			const d = this.data[i];
			const relative = d?.imbalance?.relative_perp_imbalance ?? 0;
			const fillColor = this.getRelativeColor(relative);

			const xCenter = i * (barWidth + gap) + barWidth / 2;
			const xBar = xCenter - barWidth / 2;
			ctx.fillStyle = fillColor;
			ctx.fillRect(xBar, this.padding, barWidth, this.height);
		}

		// Midline
		ctx.save();
		ctx.strokeStyle = 'rgba(255,255,255,0.7)';
		ctx.lineWidth = 1;
		ctx.setLineDash([1, 3]);
		ctx.beginPath();
		const yCenter = this.padding + this.height / 2;
		ctx.moveTo(0, yCenter);
		ctx.lineTo(totalChartWidth, yCenter);
		ctx.stroke();
		ctx.restore();

		this.pixelMapDirty = false;
	}

	parabolicTransform(x) {
		return Math.pow(x, 2);
	}

	getRelativeColor(relative) {
		const clamped = Math.max(-1, Math.min(1, relative));
		const opacity = this.parabolicTransform(Math.abs(clamped));
		if (clamped > 0) {
			return `rgba(255, 0, 0, ${opacity})`; // Red for long bias
		} else if (clamped < 0) {
			return `rgba(0, 0, 255, ${opacity})`; // Teal for short bias
		} else {
			return 'rgba(0, 0, 0, 1)'; // Neutral
		}
	}

	render(ctx, x, y, panelWidth, panelHeight, panTimeOffset = 0) {
		this.updatePixelMap();
		if (this.offscreenCanvas.width === 0 || this.offscreenCanvas.height === 0) return;

		const sx = -panTimeOffset;
		const sy = 0;
		ctx.drawImage(
			this.offscreenCanvas,
			sx * this.dpr,
			sy * this.dpr,
			panelWidth * this.dpr,
			panelHeight * this.dpr,
			x,
			y,
			panelWidth,
			panelHeight
		);
	}
}
