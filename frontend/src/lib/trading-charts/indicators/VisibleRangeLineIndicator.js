/**
 * VisibleRangeLineIndicator.js
 * Visible-range line indicator using the unified data model
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';
import { formatGroupedInteger } from '../../utils/numberFormat.js';
import { selectSpacedAxisLabels } from '../../utils/axisTicks.js';

export class VisibleRangeLineIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'line',
			field: options.field || 'value',
			color: options.color || '#ffffff',
			lineWidth: options.lineWidth || 1,
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			autoScale: false,
			backgroundColor: options.backgroundColor || '#000',
			...options
		});

		this.name = 'Visible Range Line';
		this.valueBoxColor = options.valueBoxColor || '#334155';
		this.valueBoxTextColor = options.valueBoxTextColor || '#ffffff';
		this.showMidline = options.showMidline ?? true;
	}

	/**
	 * Override render to add midline
	 */
	render(ctx, x, y, width, height) {
		// Call parent render first
		super.render(ctx, x, y, width, height);

		if (!this.showMidline) return;

		// Draw midline (50% line for relative visible-range)
		const chartWidth = this.showYAxis ? width - this.yAxisWidth : width;
		const midY = y + height / 2;

		ctx.save();
		ctx.strokeStyle = 'rgba(255, 255, 255, 0.2)';
		ctx.lineWidth = 1;
		ctx.setLineDash([2, 2]);
		ctx.beginPath();
		ctx.moveTo(x, midY);
		ctx.lineTo(x + chartWidth, midY);
		ctx.stroke();
		ctx.setLineDash([]);
		ctx.restore();
	}

	/**
	 * Calculate relative value from raw visible-range
	 */
	calculateRelativeValue(rawValue, min, max) {
		if (rawValue === null || rawValue === undefined || isNaN(rawValue)) return null;
		if (min === null || min === undefined || isNaN(min)) return 50;
		if (max === null || max === undefined || isNaN(max)) return 50;
		if (max <= min) return 50;
		return Math.max(0, Math.min(100, ((rawValue - min) / (max - min)) * 100));
	}

	getRawRange() {
		const visibleBars = this.getVisibleBars();
		let min = Infinity;
		let max = -Infinity;
		for (const bar of visibleBars) {
			if (!Number.isFinite(bar.rawValue)) continue;
			min = Math.min(min, bar.rawValue);
			max = Math.max(max, bar.rawValue);
		}
		return Number.isFinite(min) && Number.isFinite(max) ? { min, max } : null;
	}

	getCursorReadout(localY, height) {
		const range = this.getRawRange();
		const relativeValue = this.yToValue(localY, height);
		if (!range || !Number.isFinite(relativeValue)) return null;
		const rawValue =
			range.max > range.min
				? range.min + (relativeValue / 100) * (range.max - range.min)
				: range.min;
		return {
			value: rawValue,
			text: formatGroupedInteger(rawValue)
		};
	}

	/**
	 * Override getVisibleBars to process visible-range values
	 */
	getVisibleBars() {
		if (!this.timeScale || !this.dataSeries) return [];

		// Get visible data from TimeScale
		const visibleData = this.timeScale.getVisibleData();
		if (!visibleData || !visibleData.data || visibleData.data.length === 0) {
			return [];
		}

		const { data, fromIndex } = visibleData;
		const startIndex = fromIndex || 0; // Use fromIndex, fallback to 0
		const result = [];

		// First pass: get min/max for relative calculation from visible data only
		let min = Infinity;
		let max = -Infinity;

		for (const bar of data) {
			const value = bar[this.field];
			if (value !== null && value !== undefined) {
				if (value < min) min = value;
				if (value > max) max = value;
			}
		}

		// Handle case where no valid data found
		if (min === Infinity || max === -Infinity) {
			min = 0;
			max = 100;
		}

		// Second pass: create visible bars with relative values
		for (let i = 0; i < data.length; i++) {
			const bar = data[i];
			const rawValue = bar[this.field];

			const actualIndex = startIndex + i;
			const xPos = this.timeScale.indexToX(actualIndex);

			if (xPos !== null && xPos !== undefined) {
				// Calculate relative value (0-100 scale)
				const relativeValue = this.calculateRelativeValue(rawValue, min, max);

				// Only add to result if we have a valid value or position
				if (relativeValue !== null) {
					result.push({
						index: actualIndex,
						time: bar.time,
						value: relativeValue,
						rawValue: rawValue,
						x: xPos
					});
				}
			}
		}

		return result;
	}

	/**
	 * Override renderYAxis to show actual values
	 */
	renderYAxis(ctx, x, y, width, height) {
		// Background
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x, y, width, height);

		// Get visible bars for raw value range
		const visibleBars = this.getVisibleBars();
		if (visibleBars.length === 0) return;

		// Find raw min/max from visible bars
		let rawMin = Infinity;
		let rawMax = -Infinity;
		for (const bar of visibleBars) {
			if (bar.rawValue !== null && bar.rawValue !== undefined && !isNaN(bar.rawValue)) {
				if (bar.rawValue < rawMin) rawMin = bar.rawValue;
				if (bar.rawValue > rawMax) rawMax = bar.rawValue;
			}
		}

		// If no valid data, use defaults
		if (rawMin === Infinity || rawMax === -Infinity || isNaN(rawMin) || isNaN(rawMax)) {
			rawMin = 0;
			rawMax = 100;
		}

		// Labels
		ctx.fillStyle = '#666';
		ctx.font = '10px monospace';
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';

		const lastBar = visibleBars[visibleBars.length - 1];
		const boxHeight = 20;
		const triangleSize = 6;
		const desiredY = lastBar ? y + this.valueToY(lastBar.value, height) : null;
		const boxY = Number.isFinite(desiredY)
			? Math.max(y, Math.min(y + height - boxHeight, desiredY - boxHeight / 2))
			: null;
		const pointerY = Number.isFinite(boxY)
			? Math.max(boxY + 4, Math.min(boxY + boxHeight - 4, desiredY))
			: null;
		const steps = 5;
		const candidates = [];
		for (let i = 0; i <= steps; i++) {
			candidates.push({
				value: rawMin + (rawMax - rawMin) * (i / steps),
				y: y + height * (1 - i / steps)
			});
		}
		const labels = selectSpacedAxisLabels(candidates, {
			top: y,
			bottom: y + height,
			blockedRanges: Number.isFinite(boxY) ? [{ min: boxY - 2, max: boxY + boxHeight + 2 }] : []
		});
		for (const label of labels) {
			ctx.fillText(formatGroupedInteger(label.value), x + width - 5, label.y);
		}

		// Current value box with triangle pointer
		if (lastBar && Number.isFinite(boxY)) {
			ctx.fillStyle = this.valueBoxColor;
			ctx.fillRect(x + triangleSize, boxY, width - triangleSize, boxHeight);

			// Draw triangle pointer on the left side
			ctx.beginPath();
			ctx.moveTo(x + triangleSize, boxY);
			ctx.lineTo(x, pointerY);
			ctx.lineTo(x + triangleSize, boxY + boxHeight);
			ctx.closePath();
			ctx.fill();

			// Draw value text inside the box
			ctx.fillStyle = this.valueBoxTextColor;
			ctx.font = 'bold 11px monospace';
			ctx.textAlign = 'center';
			ctx.textBaseline = 'middle';
			ctx.fillText(
				formatGroupedInteger(lastBar.rawValue),
				x + width / 2 + triangleSize / 2,
				boxY + boxHeight / 2
			);
		}
	}
}
