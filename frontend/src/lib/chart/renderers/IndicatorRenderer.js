import { AXIS_VALUE_BOX_COLOR, CHART_FONT_FAMILY, drawAxisSeparator } from './axisStyle.js';
/**
 * Base class for indicator rendering with proper implementation
 * Provides common functionality for all indicators
 */

export class IndicatorRenderer {
	constructor(options = {}) {
		this.name = options.name || 'Indicator';
		this.type = options.type || 'line'; // 'line', 'histogram', 'area'
		this.field = options.field || 'value'; // Field name in bar data
		this.color = options.color || '#ffffff';
		this.valueBoxColor = options.valueBoxColor || AXIS_VALUE_BOX_COLOR;
		this.lineWidth = options.lineWidth || 1;
		this.showYAxis = options.showYAxis !== false;
		this.yAxisWidth = options.yAxisWidth || 80;
		this.autoScale = options.autoScale !== false;
		this.backgroundColor = options.backgroundColor || '#0a0a0a';
		this.formatValue = options.formatValue || ((v) => v?.toFixed?.(2) || '0');

		// Data references
		this.dataSeries = null;
		this.timeScale = null;

		// State
		this.minValue = 0;
		this.maxValue = 100;
	}

	setDataSeries(dataSeries) {
		this.dataSeries = dataSeries;
	}

	setTimeScale(timeScale) {
		this.timeScale = timeScale;
	}

	/**
	 * Get visible bars from the time scale
	 */
	getVisibleBars() {
		if (!this.timeScale || !this.dataSeries) return [];

		const visibleData = this.timeScale.getVisibleData();
		if (!visibleData || !visibleData.data || visibleData.data.length === 0) {
			return [];
		}

		const { data, fromIndex } = visibleData;
		const result = [];

		for (let i = 0; i < data.length; i++) {
			const bar = data[i];
			const value = bar[this.field];

			if (value !== null && value !== undefined) {
				const actualIndex = fromIndex + i;
				const xPos = this.timeScale.indexToX(actualIndex);

				if (xPos !== null && xPos !== undefined) {
					result.push({
						index: actualIndex,
						time: bar.time,
						value: value,
						x: xPos
					});
				}
			}
		}

		return result;
	}

	/**
	 * Convert value to Y coordinate
	 */
	valueToY(value, height) {
		if (this.maxValue === this.minValue) return height / 2;
		const ratio = (value - this.minValue) / (this.maxValue - this.minValue);
		return height * (1 - ratio);
	}

	/** Convert a pane-local Y coordinate back into the value represented by this renderer. */
	yToValue(y, height) {
		if (!Number.isFinite(y) || !Number.isFinite(height) || height <= 0) return null;
		if (this.maxValue === this.minValue) return this.minValue;
		const clampedY = Math.max(0, Math.min(height, y));
		return this.minValue + (1 - clampedY / height) * (this.maxValue - this.minValue);
	}

	/**
	 * Main render method
	 */
	render(ctx, x, y, width, height) {
		// Background
		ctx.fillStyle = this.backgroundColor;
		ctx.fillRect(x, y, width, height);

		// Get visible bars
		const visibleBars = this.getVisibleBars();
		if (visibleBars.length === 0) return;

		// Auto-scale if enabled
		if (this.autoScale) {
			this.minValue = Math.min(...visibleBars.map((b) => b.value));
			this.maxValue = Math.max(...visibleBars.map((b) => b.value));

			// Add some padding
			const range = this.maxValue - this.minValue;
			if (range > 0) {
				this.minValue -= range * 0.1;
				this.maxValue += range * 0.1;
			} else {
				// If all values are the same, center them
				this.minValue = this.minValue - 1;
				this.maxValue = this.maxValue + 1;
			}
		}

		// Calculate chart area
		const chartWidth = this.showYAxis ? width - this.yAxisWidth : width;

		// Render based on type
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();

		switch (this.type) {
			case 'line':
				this.renderLine(ctx, visibleBars, x, y, chartWidth, height);
				break;
			case 'histogram':
				this.renderHistogram(ctx, visibleBars, x, y, chartWidth, height);
				break;
			case 'area':
				this.renderArea(ctx, visibleBars, x, y, chartWidth, height);
				break;
		}

		ctx.restore();

		// Render Y-axis if enabled
		if (this.showYAxis) {
			this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height);
		}
	}

	/**
	 * Render line chart
	 */
	renderLine(ctx, visibleBars, x, y, width, height) {
		if (visibleBars.length < 2) return;

		ctx.strokeStyle = this.color;
		ctx.lineWidth = this.lineWidth;
		ctx.beginPath();

		let started = false;
		for (const bar of visibleBars) {
			const xPos = bar.x;
			const yPos = y + this.valueToY(bar.value, height);

			if (!started) {
				ctx.moveTo(xPos, yPos);
				started = true;
			} else {
				ctx.lineTo(xPos, yPos);
			}
		}

		ctx.stroke();
	}

	/**
	 * Render histogram
	 */
	renderHistogram(ctx, visibleBars, x, y, width, height) {
		const barWidth = this.timeScale.getBarWidth();
		const midY = y + height / 2;

		for (const bar of visibleBars) {
			const xPos = bar.x;
			const yPos = y + this.valueToY(bar.value, height);
			const barHeight = midY - yPos;

			ctx.fillStyle = bar.value >= 0 ? '#26a69a' : '#ef5350';
			ctx.fillRect(xPos - barWidth / 2, Math.min(yPos, midY), barWidth, Math.abs(barHeight));
		}
	}

	/**
	 * Render area chart
	 */
	renderArea(ctx, visibleBars, x, y, width, height) {
		if (visibleBars.length < 2) return;

		// Create gradient
		const gradient = ctx.createLinearGradient(0, y, 0, y + height);
		gradient.addColorStop(0, this.color + '40');
		gradient.addColorStop(1, this.color + '00');

		ctx.fillStyle = gradient;
		ctx.beginPath();

		// Start from bottom left
		ctx.moveTo(visibleBars[0].x, y + height);

		// Draw line to all points
		for (const bar of visibleBars) {
			const xPos = bar.x;
			const yPos = y + this.valueToY(bar.value, height);
			ctx.lineTo(xPos, yPos);
		}

		// Close path at bottom right
		ctx.lineTo(visibleBars[visibleBars.length - 1].x, y + height);
		ctx.closePath();
		ctx.fill();

		// Draw line on top
		this.renderLine(ctx, visibleBars, x, y, width, height);
	}

	/**
	 * Render Y-axis
	 */
	renderYAxis(ctx, x, y, width, height) {
		// Background
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		drawAxisSeparator(ctx, x, y, height);

		// Labels
		ctx.fillStyle = '#ffffff';
		ctx.font = `10px ${CHART_FONT_FAMILY}`;
		ctx.textAlign = 'center';
		ctx.textBaseline = 'middle';

		const steps = 5;
		for (let i = 0; i <= steps; i++) {
			const value = this.minValue + (this.maxValue - this.minValue) * (i / steps);
			const yPos = y + height * (1 - i / steps);

			ctx.fillText(this.formatValue(value), x + width / 2, yPos);
		}

		// Current value box
		const visibleBars = this.getVisibleBars();
		if (visibleBars.length > 0) {
			const lastBar = visibleBars[visibleBars.length - 1];
			const currentY = y + this.valueToY(lastBar.value, height);
			const boxHeight = 20;
			const boxY = currentY - boxHeight / 2;

			// Ensure box stays within bounds
			const clampedBoxY = Math.max(y, Math.min(y + height - boxHeight, boxY));

			// Draw the box
			ctx.fillStyle = '#fff';
			ctx.fillRect(x, clampedBoxY, width, boxHeight);

			// Draw value text
			ctx.fillStyle = '#000';
			ctx.font = `bold 11px ${CHART_FONT_FAMILY}`;
			ctx.textAlign = 'center';
			ctx.textBaseline = 'middle';
			ctx.fillText(this.formatValue(lastBar.value), x + width / 2, clampedBoxY + boxHeight / 2);
		}
	}

	/**
	 * Cleanup
	 */
	destroy() {
		this.dataSeries = null;
		this.timeScale = null;
	}
}
