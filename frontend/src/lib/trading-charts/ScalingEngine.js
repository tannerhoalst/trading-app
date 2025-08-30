// scaling_engine.js

/**
 * A basic scaling engine that manages conversion from data space (time in ms and price)
 * to pixel coordinates. It holds the visible ranges (time and price) along with the chart dimensions.
 */
export class ScalingEngine {
	/**
	 * @param {Object} config
	 * @param {number} config.startTimeMs   - Start of visible time window, in milliseconds.
	 * @param {number} config.endTimeMs     - End of visible time window, in milliseconds.
	 * @param {number} config.minPrice      - Minimum price visible (un-padded).
	 * @param {number} config.maxPrice      - Maximum price visible (un-padded).
	 * @param {number} config.width         - Total chart width in CSS pixels (including rightMargin).
	 * @param {number} config.height        - Total chart height in CSS pixels.
	 * @param {number} [config.rightMargin=40] - Pixels reserved on right for axis labels.
	 * @param {number} [config.priceMargin=0]  - Fractional pad for price range (e.g. 0.15 for 15%).
	 */
	constructor({
		startTimeMs,
		endTimeMs,
		minPrice,
		maxPrice,
		width,
		height,
		rightMargin = 40,
		priceMargin = 0
	}) {
		this.startTimeMs = startTimeMs;
		this.endTimeMs = endTimeMs;
		this.minPrice = minPrice;
		this.maxPrice = maxPrice;
		this.rightMargin = rightMargin;
		this.priceMargin = priceMargin;

		// The actual drawable time-axis width excludes the right margin:
		this.width = width - rightMargin;
		this.height = height;
	}

	/**
	 * Map a millisecond timestamp into X-pixels.
	 * @param {number} tMs  - Time in ms.
	 * @returns {number}    - X coordinate in CSS pixels.
	 */
	timeToX(tMs) {
		const duration = this.endTimeMs - this.startTimeMs;
		if (duration <= 0) return 0;
		const rel = (tMs - this.startTimeMs) / duration;
		return rel * this.width;
	}

	/**
	 * Map a price into Y-pixels, applying the configured priceMargin.
	 * Higher prices → smaller Y (top of canvas).
	 * @param {number} price
	 */
	priceToY(price) {
		let minP = this.minPrice;
		let maxP = this.maxPrice;
		const span = maxP - minP;
		if (span <= 0) return this.height / 2;

		// apply vertical padding
		const pad = span * this.priceMargin;
		minP -= pad;
		maxP += pad;

		const relPrice = (price - minP) / (maxP - minP);
		// invert so maxP→0px, minP→height
		return this.height * (1 - relPrice);
	}
	
	/**
	 * Convert Y-coordinate back to price value
	 * @param {number} y - Y coordinate in CSS pixels
	 * @returns {number} - Price value
	 */
	yToPrice(y) {
		let minP = this.minPrice;
		let maxP = this.maxPrice;
		const span = maxP - minP;
		if (span <= 0) return (minP + maxP) / 2;
		
		// apply vertical padding
		const pad = span * this.priceMargin;
		minP -= pad;
		maxP += pad;
		
		// Convert y back to price (inverse of priceToY)
		const relY = 1 - (y / this.height);
		return minP + relY * (maxP - minP);
	}

	/**
	 * Change the visible time window.
	 * @param {number} startTimeMs
	 * @param {number} endTimeMs
	 */
	updateTimeRange(startTimeMs, endTimeMs) {
		this.startTimeMs = startTimeMs;
		this.endTimeMs = endTimeMs;
	}

	/**
	 * Change the visible price window *before* padding.
	 * @param {number} minPrice
	 * @param {number} maxPrice
	 */
	updatePriceRange(minPrice, maxPrice) {
		this.minPrice = minPrice;
		this.maxPrice = maxPrice;
	}

	/**
	 * Change chart dimensions (e.g. on resize).
	 * @param {number} totalWidth
	 * @param {number} height
	 */
	updateDimensions(totalWidth, height) {
		this.width = totalWidth - this.rightMargin;
		this.height = height;
	}
	
	/**
	 * Get minimum value (with padding applied)
	 */
	get minValue() {
		const span = this.maxPrice - this.minPrice;
		const pad = span * this.priceMargin;
		return this.minPrice - pad;
	}
	
	/**
	 * Get maximum value (with padding applied)
	 */
	get maxValue() {
		const span = this.maxPrice - this.minPrice;
		const pad = span * this.priceMargin;
		return this.maxPrice + pad;
	}
}
