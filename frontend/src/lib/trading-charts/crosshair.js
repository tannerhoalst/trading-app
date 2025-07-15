// crosshair.js

export class Crosshair {
	/**
	 * @param {Object} options - Crosshair styling options.
	 * @param {string} options.color - The color of the crosshair lines.
	 * @param {number} options.lineWidth - The line width (in CSS pixels).
	 * @param {number[]} options.dashPattern - The dash pattern for the dotted line.
	 */
	constructor(options = {}) {
		this.options = {
			color: options.color || '#FFFFFF', // Bright white by default
			lineWidth: options.lineWidth || 1.5, // Thicker line
			dashPattern: options.dashPattern || [2, 2] // Short dashes
		};
		this.x = 0;
		this.y = 0;
		this.visible = true; // Default to visible
	}

	/**
	 * Update the crosshair position.
	 * @param {number} x - The new x coordinate (in CSS pixels).
	 * @param {number} y - The new y coordinate (in CSS pixels).
	 */
	updatePosition(x, y) {
		this.x = x;
		this.y = y;
	}

	/**
	 * Set crosshair visibility.
	 * @param {boolean} visible - True to show the crosshair.
	 */
	setVisible(visible) {
		this.visible = visible;
	}

	/**
	 * Renders the crosshair on the provided canvas context.
	 * @param {CanvasRenderingContext2D} ctx - The canvas drawing context.
	 * @param {number} canvasWidth - The canvas width (in CSS pixels).
	 * @param {number} canvasHeight - The canvas height (in CSS pixels).
	 */
	render(ctx, canvasWidth, canvasHeight) {
		if (!this.visible) return;
		
		const dpr = window.devicePixelRatio || 1;

		ctx.save();
		// Draw primary crosshair lines
		ctx.strokeStyle = this.options.color;
		ctx.lineWidth = this.options.lineWidth;
		ctx.setLineDash(this.options.dashPattern);
		ctx.beginPath();

		// Adjust x and y for crisp lines
		const crispX = Math.floor(this.x * dpr) / dpr + 0.5 / dpr;
		const crispY = Math.floor(this.y * dpr) / dpr + 0.5 / dpr;

		// Draw vertical line
		ctx.moveTo(crispX, 0);
		ctx.lineTo(crispX, canvasHeight);
		
		// Draw horizontal line
		ctx.moveTo(0, crispY);
		ctx.lineTo(canvasWidth, crispY);
		
		ctx.stroke();
		
		// Draw position label
		this._drawPositionLabel(ctx, crispX, crispY, canvasWidth, canvasHeight);
		
		ctx.restore();
	}
	
	/**
	 * Draw a small label with position information
	 * @private
	 */
	_drawPositionLabel(ctx, x, y, canvasWidth, canvasHeight) {
		const padding = 5;
		const labelHeight = 20;
		const labelWidth = 80;
		
		// Format coordinates for display
		const xDisplay = Math.round(x);
		const yDisplay = Math.round(y);
		const text = `${xDisplay},${yDisplay}`;
		
		// Calculate position to ensure label stays within canvas
		let labelX = x + padding;
		let labelY = y + padding;
		
		// Adjust if too close to edge
		if (labelX + labelWidth > canvasWidth) {
			labelX = x - labelWidth - padding;
		}
		
		if (labelY + labelHeight > canvasHeight) {
			labelY = y - labelHeight - padding;
		}
		
		// Draw background with border
		ctx.fillStyle = 'rgba(0, 0, 0, 0.8)';
		ctx.fillRect(labelX, labelY, labelWidth, labelHeight);
		ctx.strokeStyle = 'rgba(255, 255, 255, 0.5)';
		ctx.lineWidth = 1;
		ctx.strokeRect(labelX, labelY, labelWidth, labelHeight);
		
		// Draw text
		ctx.fillStyle = '#FFFFFF';
		ctx.font = 'bold 10px sans-serif';
		ctx.textAlign = 'center';
		ctx.textBaseline = 'middle';
		ctx.fillText(text, labelX + labelWidth / 2, labelY + labelHeight / 2);
	}
}
