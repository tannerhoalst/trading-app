// PerpImbalance.js

class PerpImbalance {
	/**
	 * Creates a new instance of the PerpImbalance indicator.
	 * @param {number} windowSize - The number of data points to use for the rolling window (default 1440).
	 */
	constructor(windowSize = 1440) {
		this.windowSize = windowSize;
		this.values = []; // Holds the raw differences over the rolling window.
	}

	/**
	 * Updates the indicator with new values and calculates the normalized imbalance.
	 * @param {number} perpCvd - The cumulative signed volume from the perpetual futures market.
	 * @param {number} spotCvd - The cumulative signed volume from the spot market.
	 * @returns {number} - The normalized imbalance value between -1 and 1.
	 */
	update(perpCvd, spotCvd) {
		// Calculate the raw difference between perp and spot CVD.
		const raw = perpCvd - spotCvd;

		// Add the raw value to the rolling window.
		this.values.push(raw);

		// Ensure the window does not exceed the defined size.
		if (this.values.length > this.windowSize) {
			this.values.shift(); // Remove the oldest data point.
		}

		// Find the minimum and maximum values within the current window.
		const min = Math.min(...this.values);
		const max = Math.max(...this.values);

		// If no variation exists, return 0 to avoid division by zero.
		if (max === min) {
			return 0;
		}

		// Normalize the raw value to a 0-1 range, then scale to a -1 to 1 range.
		let normalized = ((raw - min) / (max - min)) * 2 - 1;

		// Cap the result between -1 and 1.
		normalized = Math.max(-1, Math.min(1, normalized));

		return normalized;
	}
}

// Example usage:
// const indicator = new PerpImbalance(1440); // For a 5-day window with 1440 bars.
// let normalizedValue = indicator.update(perpCvdValue, spotCvdValue);
// console.log(normalizedValue);

export default PerpImbalance;
