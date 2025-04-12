export class PerpImbalance {
	constructor(options = {}) {
		// Options for the bars and the open interest line.
		this.options = {
			barWidth: options.barWidth || 1,
			gap: options.gap !== undefined ? options.gap : 0,
			lineColor: options.lineColor || '#fff',
			lineWidth: options.lineWidth || 1
		};

		// Offscreen canvases – one for the background (perp imbalance) and one for dynamic (open interest line).
		this.backgroundCanvas = document.createElement('canvas');
		this.backgroundCtx = this.backgroundCanvas.getContext('2d');
		this.dynamicCanvas = document.createElement('canvas');
		this.dynamicCtx = this.dynamicCanvas.getContext('2d');
		this.dpr = window.devicePixelRatio || 1;

		// Dimensions (set by updateDimensions).
		this.totalChartWidth = 0;
		this.visibleWidth = 0;
		this.visibleHeight = 0;
		this.padding = options.padding !== undefined ? options.padding : 5;

		// Circular buffer for data.
		// Each data point is expected to have:
		// {
		//   time: Number,
		//   perpimbalance: { color: <string> },
		//   openinterest: { raw: number, relative: number, y: number }
		// }
		this.data = [];
		this.maxDataPoints = 10080;
		this.head = 0;
		this.size = 0;

		// For drawing the open interest line incrementally.
		this.lastMapping = null; // { x, y }
	}

	// Return data in chronological order.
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

	// Update canvas dimensions and recreate offscreen canvases.
	updateDimensions(totalChartWidth, visibleWidth, visibleHeight, dpr) {
		this.totalChartWidth = totalChartWidth;
		this.visibleWidth = visibleWidth;
		this.visibleHeight = visibleHeight;
		this.dpr = dpr;

		// Setup dynamic canvas for the open interest line.
		this.dynamicCanvas.width = totalChartWidth * dpr;
		this.dynamicCanvas.height = visibleHeight * dpr;
		this.dynamicCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// Setup background canvas for the perp imbalance “columns.”
		this.backgroundCanvas.width = totalChartWidth * dpr;
		this.backgroundCanvas.height = visibleHeight * dpr;
		this.backgroundCtx.setTransform(dpr, 0, 0, dpr, 0, 0);

		// Rebuild the background from scratch.
		this.initializeStaticBackground();

		if (this.size > 0) {
			this.updatePixelMapFull();
		}
	}

	// Draws a full background based on the data’s perpimbalance.color.
	// Here we fill each column with the corresponding color.
	initializeStaticBackground() {
		this.backgroundCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		for (let i = 0; i < ordered.length; i++) {
			const d = ordered[i];
			const x = i * columnWidth;
			// Use the perpimbalance color for this data point (fall back to black).
			const fillColor = d.perpimbalance && d.perpimbalance.color ? d.perpimbalance.color : '#000';
			this.backgroundCtx.fillStyle = fillColor;
			this.backgroundCtx.fillRect(x, 0, columnWidth, this.visibleHeight);
		}
	}

	// Full redraw: update both the background and the open interest line.
	updatePixelMapFull() {
		// Rebuild background.
		this.initializeStaticBackground();

		// Draw the open interest line on the dynamic canvas.
		const ordered = this.getOrderedData();
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const mappings = [];
		for (let i = 0; i < ordered.length; i++) {
			const x = i * columnWidth;
			// Use the precomputed openinterest.y
			const y =
				ordered[i].openinterest && typeof ordered[i].openinterest.y === 'number'
					? ordered[i].openinterest.y
					: this.visibleHeight;
			mappings.push({ x, y });
		}
		this.lastMapping = mappings[mappings.length - 1] || null;

		// Clear the dynamic canvas.
		this.dynamicCtx.clearRect(0, 0, this.totalChartWidth, this.visibleHeight);

		if (mappings.length > 0) {
			this.dynamicCtx.save();
			this.dynamicCtx.beginPath();
			this.dynamicCtx.moveTo(mappings[0].x, mappings[0].y);
			for (let i = 1; i < mappings.length; i++) {
				this.dynamicCtx.lineTo(mappings[i].x, mappings[i].y);
			}
			this.dynamicCtx.strokeStyle = this.options.lineColor;
			this.dynamicCtx.lineWidth = this.options.lineWidth;
			this.dynamicCtx.stroke();
			this.dynamicCtx.restore();
		}
	}

	// Incrementally update the pixel map by shifting the existing drawings.
	updatePixelMapNewPoint(newMapping, newBgColor) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;

		// Shift the background canvas.
		this.backgroundCtx.drawImage(
			this.backgroundCanvas,
			columnWidth * this.dpr,
			0,
			(this.totalChartWidth - columnWidth) * this.dpr,
			this.visibleHeight * this.dpr,
			0,
			0,
			this.totalChartWidth - columnWidth,
			this.visibleHeight
		);
		// Clear the rightmost column and fill it with the new background color.
		this.backgroundCtx.clearRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);
		this.backgroundCtx.fillStyle = newBgColor;
		this.backgroundCtx.fillRect(
			this.totalChartWidth - columnWidth,
			0,
			columnWidth,
			this.visibleHeight
		);

		// Shift the dynamic canvas (open interest line) similarly.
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

		// Draw the new segment of the open interest line.
		if (this.lastMapping) {
			this.dynamicCtx.save();
			this.dynamicCtx.beginPath();
			this.dynamicCtx.moveTo(this.lastMapping.x, this.lastMapping.y);
			this.dynamicCtx.lineTo(newMapping.x, newMapping.y);
			this.dynamicCtx.strokeStyle = this.options.lineColor;
			this.dynamicCtx.lineWidth = this.options.lineWidth;
			this.dynamicCtx.stroke();
			this.dynamicCtx.restore();
		}
		this.lastMapping = newMapping;
	}

	// Adds a new data point.
	// newPoint is expected to have:
	// { time, perpimbalance: { color }, openinterest: { raw, relative, y } }
	newDataPoint(newPoint) {
		const columnWidth = this.totalChartWidth / this.maxDataPoints;
		const oiY =
			newPoint.openinterest && typeof newPoint.openinterest.y === 'number'
				? newPoint.openinterest.y
				: this.visibleHeight;
		// Decide whether a full update is needed if you want to trigger it when the new open interest
		// goes beyond a certain threshold. For now, we simply do an incremental update.
		if (this.size === 0) {
			this.data.push(newPoint);
			this.size++;
			const mapping = { x: 0, y: oiY };
			this.lastMapping = mapping;
			this.updatePixelMapFull();
			return;
		} else {
			if (this.size < this.maxDataPoints) {
				this.data.push(newPoint);
				this.size++;
			} else {
				this.data[this.head] = newPoint;
				this.head = (this.head + 1) % this.maxDataPoints;
			}
			const mapping = {
				x:
					this.size < this.maxDataPoints
						? (this.size - 1) * columnWidth
						: (this.maxDataPoints - 1) * columnWidth,
				y: oiY
			};
			const newBgColor =
				newPoint.perpimbalance && newPoint.perpimbalance.color
					? newPoint.perpimbalance.color
					: '#000';
			this.updatePixelMapNewPoint(mapping, newBgColor);
		}
	}

	// Updates the current (in-progress) data point.
	updateCurrentPoint(updatedPoint) {
		if (this.size === 0) return;
		const lastIndex =
			this.size < this.maxDataPoints
				? this.size - 1
				: (this.head + this.maxDataPoints - 1) % this.maxDataPoints;
		this.data[lastIndex] = updatedPoint;
		// For simplicity, perform a full redraw.
		this.updatePixelMapFull();
	}

	// Composite render: draws both background and dynamic canvases onto the given context.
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
