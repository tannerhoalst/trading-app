import {
	AXIS_VALUE_BOX_COLOR,
	CHART_FONT_FAMILY,
	axisLabelCenter,
	drawAxisSeparator
} from './axisStyle.js';
// YAxis.js - Handles y-axis rendering for charts and indicators

import { generateInteriorTicks } from '../core/axisTicks.js';
import { AXIS_VALUE_LABEL_HEIGHT, drawAxisValueLabel } from './AxisValueLabel.js';

export class YAxis {
	constructor(options = {}) {
		// Configuration
		this.width = options.width || 80; // Increased default width
		this.textColor = options.textColor || '#ffffff';
		this.fontSize = options.fontSize || 11;
		this.fontFamily = options.fontFamily || CHART_FONT_FAMILY;
		this.backgroundColor = options.backgroundColor || '#000'; // Dark background for Y-axis
		this.gridLineColor = options.gridLineColor || '#1a1a1a';
		this.currentPriceBoxColor = options.currentPriceBoxColor || AXIS_VALUE_BOX_COLOR;
		this.currentPriceTextColor = options.currentPriceTextColor || '#ffffff';
		this.currentPriceLineColor = options.currentPriceLineColor || 'rgba(255,255,255,0.8)';
		this.priceDecimals = options.priceDecimals ?? 2;
		this.tickCount = options.tickCount || 8;
		this.padding = options.padding || 5;

		// State - initialize with reasonable defaults for Bitcoin
		this.minValue = options.initialMin || 100000;
		this.maxValue = options.initialMax || 120000;
		this.currentValue = null;
		this.height = 0;
		this.dpr = window.devicePixelRatio || 1;
	}

	/**
	 * Update the value range for the axis
	 */
	updateRange(min, max) {
		if (min == null || max == null || isNaN(min) || isNaN(max)) {
			return; // Don't update if values are invalid
		}
		this.minValue = min;
		this.maxValue = max;
	}

	/**
	 * Set the current value (for the highlighted box)
	 */
	setCurrentValue(value) {
		this.currentValue = value;
	}

	/**
	 * Update dimensions
	 */
	updateDimensions(height) {
		this.height = height;
	}

	/**
	 * Generate "nice" round numbers for the axis
	 */
	generateNiceNumbers(min, max, targetCount = this.tickCount) {
		return generateInteriorTicks(min, max, targetCount);
	}

	/**
	 * Format a value for display
	 */
	formatValue(value, formatOptions = {}) {
		if (value == null || isNaN(value)) return '';

		const { forceDecimals, isPercentage, isInteger, isPrice } = formatOptions;

		// Handle specific formatting types
		if (isInteger) {
			return Math.round(value).toLocaleString();
		}

		if (isPrice) {
			// Use the selected instrument’s price precision for ticks and crosshair labels.
			const formatted = value.toFixed(this.priceDecimals);
			if (Math.abs(value) >= 1000) {
				const parts = formatted.split('.');
				parts[0] = parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, ',');
				return parts.join('.');
			}
			return formatted;
		}

		if (isPercentage) {
			return value.toFixed(2) + '%';
		}

		// Default formatting logic
		let decimals = forceDecimals;
		if (decimals == null) {
			const absValue = Math.abs(value);
			if (absValue >= 10000) {
				decimals = 0;
			} else if (absValue >= 1000) {
				decimals = 1;
			} else if (absValue >= 100) {
				decimals = 2;
			} else if (absValue >= 10) {
				decimals = 3;
			} else if (absValue >= 1) {
				decimals = 4;
			} else {
				decimals = 6;
			}
		}

		// Format with appropriate decimals
		const formatted = value.toFixed(decimals);

		// Add thousand separators for large numbers
		if (Math.abs(value) >= 1000) {
			const parts = formatted.split('.');
			parts[0] = parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, ',');
			return parts.join('.');
		}

		return formatted;
	}

	/**
	 * Convert value to Y pixel position (relative to the axis origin)
	 */
	valueToY(value, y = 0) {
		if (this.maxValue === this.minValue || this.maxValue == null || this.minValue == null) {
			return y + this.height / 2;
		}
		const range = this.maxValue - this.minValue;
		if (range === 0) return y + this.height / 2;

		// Apply same padding as ScalingEngine (10% by default)
		const padding = range * 0.1;
		const paddedMin = this.minValue - padding;
		const paddedMax = this.maxValue + padding;
		const paddedRange = paddedMax - paddedMin;

		const ratio = (value - paddedMin) / paddedRange;
		// Invert: higher values at top (lower y)
		// Return absolute position including the y offset
		return y + (1 - ratio) * this.height;
	}

	/**
	 * Render the y-axis
	 * @param {CanvasRenderingContext2D} ctx - Canvas context
	 * @param {number} x - X position
	 * @param {number} y - Y position
	 * @param {number} width - Width of the axis
	 * @param {number} height - Height of the axis
	 * @param {Object} options - Rendering options
	 */
	render(ctx, x, y, width, height, options = {}) {
		const {
			showGrid = true,
			showCurrentValue = true,
			showCurrentLine = showCurrentValue,
			gridWidth = 0,
			formatOptions = {}
		} = options;

		// Update dimensions
		this.width = width;
		this.height = height;

		// The chart-wide last-price line needs its own plot-area clip. Drawing it after the
		// axis clip would discard everything to the left of the price labels.
		if (showCurrentLine && this.currentValue != null && gridWidth > 0) {
			const pixelRatio = Math.max(1, this.dpr);
			const rawCurrentY = this.valueToY(this.currentValue, y);
			const currentY = (Math.floor(rawCurrentY * pixelRatio) + 0.5) / pixelRatio;
			ctx.save();
			ctx.beginPath();
			ctx.rect(x - gridWidth, y, gridWidth, height);
			ctx.clip();
			ctx.strokeStyle = this.currentPriceLineColor;
			// Match the crosshair's light, short-dashed stroke.
			ctx.lineWidth = 1;
			ctx.lineCap = 'butt';
			ctx.setLineDash([2, 2]);
			ctx.beginPath();
			ctx.moveTo(x - gridWidth, currentY);
			ctx.lineTo(x, currentY);
			ctx.stroke();
			ctx.setLineDash([]);
			ctx.restore();
		}

		// Save context state
		ctx.save();

		// Set clipping region to prevent overflow
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();

		// Clear axis area
		ctx.fillStyle = this.backgroundColor;
		ctx.fillRect(x, y, width, height);
		drawAxisSeparator(ctx, x, y, height);

		// Set text properties
		ctx.font = `${this.fontSize}px ${this.fontFamily}`;
		ctx.textAlign = 'center';
		ctx.textBaseline = 'middle';

		// Generate nice tick values (only if we have valid range)
		if (this.minValue == null || this.maxValue == null) {
			ctx.restore();
			return;
		}
		const ticks = this.generateNiceNumbers(this.minValue, this.maxValue);

		// Draw ticks and grid lines
		ticks.forEach((value) => {
			const tickY = y + this.valueToY(value);

			// Skip if too close to current value box
			if (showCurrentValue && this.currentValue != null) {
				const currentY = y + this.valueToY(this.currentValue);
				if (Math.abs(tickY - currentY) < 15) return;
			}

			// Draw grid line if requested
			if (showGrid && gridWidth > 0) {
				ctx.strokeStyle = this.gridLineColor;
				ctx.lineWidth = 0.5;
				ctx.setLineDash([2, 4]);
				ctx.beginPath();
				ctx.moveTo(x - gridWidth, tickY);
				ctx.lineTo(x - 3, tickY);
				ctx.stroke();
				ctx.setLineDash([]);
			}

			// Draw tick mark
			ctx.strokeStyle = this.textColor;
			ctx.lineWidth = 1;
			ctx.beginPath();
			ctx.moveTo(x, tickY);
			ctx.lineTo(x + 3, tickY);
			ctx.stroke();

			// Align with the text inside the current-value chevron.
			ctx.fillStyle = this.textColor;
			const label = this.formatValue(value, formatOptions);
			ctx.fillText(label, axisLabelCenter(x, this.width), tickY);
		});

		// Draw current value box if requested
		if (showCurrentValue && this.currentValue != null) {
			const currentY = this.valueToY(this.currentValue, y);

			drawAxisValueLabel(ctx, {
				x,
				y: currentY - AXIS_VALUE_LABEL_HEIGHT / 2,
				width: this.width,
				text: this.formatValue(this.currentValue, formatOptions),
				color: this.currentPriceBoxColor,
				textColor: this.currentPriceTextColor
			});

			// Reset text alignment for other labels
			ctx.textAlign = 'center';
			ctx.textBaseline = 'middle';
		}

		// Restore context state
		ctx.restore();
	}

	/**
	 * Render a simplified axis for indicators
	 */
	renderIndicator(ctx, x, y, height, currentValue = null) {
		this.render(ctx, x, y, height, {
			showGrid: false,
			showCurrentValue: currentValue != null,
			gridWidth: 0,
			isIndicator: true
		});

		if (currentValue != null) {
			this.currentValue = currentValue;
		}
	}
}
