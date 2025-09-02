// YAxis.js - Handles y-axis rendering for charts and indicators

export class YAxis {
	constructor(options = {}) {
		// Configuration
		this.width = options.width || 80; // Increased default width
		this.textColor = options.textColor || '#808080';
		this.fontSize = options.fontSize || 11;
		this.fontFamily = options.fontFamily || 'monospace';
		this.backgroundColor = options.backgroundColor || '#0E1013'; // Dark background for Y-axis
		this.gridLineColor = options.gridLineColor || '#1a1a1a';
		this.currentPriceBoxColor = options.currentPriceBoxColor || '#ff4976';
		this.currentPriceTextColor = options.currentPriceTextColor || '#ffffff';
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
		const range = max - min;
		if (range <= 0) return [min];
		
		// Calculate raw step size
		const rawStep = range / (targetCount - 1);
		
		// Find the order of magnitude
		const magnitude = Math.pow(10, Math.floor(Math.log10(rawStep)));
		
		// Calculate normalized step (between 1 and 10)
		const normalizedStep = rawStep / magnitude;
		
		// Round to nice values (1, 2, 2.5, 5, 10)
		let niceStep;
		if (normalizedStep <= 1) niceStep = 1;
		else if (normalizedStep <= 2) niceStep = 2;
		else if (normalizedStep <= 2.5) niceStep = 2.5;
		else if (normalizedStep <= 5) niceStep = 5;
		else niceStep = 10;
		
		niceStep *= magnitude;
		
		// Calculate nice min and max
		const niceMin = Math.floor(min / niceStep) * niceStep;
		const niceMax = Math.ceil(max / niceStep) * niceStep;
		
		// Generate tick values
		const ticks = [];
		for (let value = niceMin; value <= niceMax; value += niceStep) {
			if (value >= min && value <= max) {
				ticks.push(value);
			}
		}
		
		// Ensure we have at least min and max
		if (ticks.length === 0 || ticks[0] > min) {
			ticks.unshift(min);
		}
		if (ticks[ticks.length - 1] < max) {
			ticks.push(max);
		}
		
		return ticks;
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
			// Always 2 decimals for prices
			const formatted = value.toFixed(2);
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
			gridWidth = 0,
			formatOptions = {}
		} = options;
		
		// Update dimensions
		this.width = width;
		this.height = height;
		
		// Save context state
		ctx.save();
		
		// Set clipping region to prevent overflow
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		
		// Clear axis area
		ctx.fillStyle = this.backgroundColor;
		ctx.fillRect(x, y, width, height);
		
		// Set text properties
		ctx.font = `${this.fontSize}px ${this.fontFamily}`;
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';
		
		// Generate nice tick values (only if we have valid range)
		if (this.minValue == null || this.maxValue == null) {
			ctx.restore();
			return;
		}
		const ticks = this.generateNiceNumbers(this.minValue, this.maxValue);
		
		// Draw ticks and grid lines
		ticks.forEach(value => {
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
			
			// Draw label on far right
			ctx.fillStyle = this.textColor;
			const label = this.formatValue(value, formatOptions);
			ctx.fillText(label, x + this.width - 5, tickY);
		});
		
		// Draw current value box if requested
		if (showCurrentValue && this.currentValue != null) {
			const currentY = this.valueToY(this.currentValue, y);
			
			// Draw box background with triangle pointer
			const boxHeight = 20;
			const boxY = currentY - boxHeight / 2;
			const triangleSize = 6;
			
			// Draw the box
			ctx.fillStyle = this.currentPriceBoxColor;
			ctx.fillRect(x + triangleSize, boxY, this.width - triangleSize, boxHeight);
			
			// Draw triangle pointer on the left side of the box
			ctx.beginPath();
			ctx.moveTo(x + triangleSize, boxY);
			ctx.lineTo(x, currentY);
			ctx.lineTo(x + triangleSize, boxY + boxHeight);
			ctx.closePath();
			ctx.fill();
			
			// Draw value text inside the box
			ctx.fillStyle = this.currentPriceTextColor;
			ctx.font = `bold ${this.fontSize}px ${this.fontFamily}`;
			ctx.textAlign = 'center';
			ctx.textBaseline = 'middle';
			const label = this.formatValue(this.currentValue, formatOptions);
			ctx.fillText(label, x + this.width / 2 + triangleSize / 2, currentY);
			
			// Reset text alignment for other labels
			ctx.textAlign = 'right';
			ctx.textBaseline = 'middle';
			
			// Draw connecting line to chart
			if (gridWidth > 0) {
				ctx.strokeStyle = this.currentPriceBoxColor;
				ctx.lineWidth = 1;
				ctx.setLineDash([2, 2]);
				ctx.beginPath();
				ctx.moveTo(x - gridWidth, currentY);
				ctx.lineTo(x, currentY);
				ctx.stroke();
				ctx.setLineDash([]);
			}
		}
		
		// Draw vertical separator line
		ctx.strokeStyle = '#333';
		ctx.lineWidth = 1;
		ctx.beginPath();
		ctx.moveTo(x, y);
		ctx.lineTo(x, y + height);
		ctx.stroke();
		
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