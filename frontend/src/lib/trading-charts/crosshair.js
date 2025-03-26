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
			color: options.color || 'rgba(255,255,255,0.7)',
			lineWidth: options.lineWidth || 1,
			dashPattern: options.dashPattern || [1, 3]
		};
		this.x = 0;
		this.y = 0;
		this.visible = false;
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
		ctx.save();
		ctx.strokeStyle = this.options.color;
		ctx.lineWidth = this.options.lineWidth;
		ctx.setLineDash(this.options.dashPattern);
		ctx.beginPath();

		const dpr = window.devicePixelRatio || 1;
		// Adjust x and y so that when scaled they fall on half‑pixel boundaries in device space.
		const crispX = Math.floor(this.x * dpr) / dpr + 0.5 / dpr;
		const crispY = Math.floor(this.y * dpr) / dpr + 0.5 / dpr;

		// Draw vertical line.
		ctx.moveTo(crispX, 0);
		ctx.lineTo(crispX, canvasHeight);
		// Draw horizontal line.
		ctx.moveTo(0, crispY);
		ctx.lineTo(canvasWidth, crispY);
		ctx.stroke();
		ctx.restore();
	}
}
