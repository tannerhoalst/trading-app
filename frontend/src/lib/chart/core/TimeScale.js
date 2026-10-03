/**
 * TimeScale.js
 * Professional time scale implementation following TradingView's architecture
 *
 * Key concepts:
 * - Logical coordinates: Data indices (can be fractional for smooth scrolling)
 * - Visual coordinates: Pixel positions on screen
 * - Visible logical range: The range of logical indices currently visible
 * - Bar spacing: Automatically calculated based on zoom level
 */

export class TimeScale {
	constructor(options = {}) {
		// Dimensions
		this.width = options.width || 800;
		this.rightMargin = options.rightMargin || 80;

		// Data reference
		this.data = [];
		this.timestamps = [];
		this.followingLive = true;

		// Logical coordinates (in data index space)
		this.logicalRange = {
			from: 0, // Can be negative (before first data point)
			to: 100 // Can exceed data.length (after last data point)
		};

		// Visual settings
		this.barSpacing = 0.5; // Minimum spacing between bars
		this.minBarSpacing = 0.5;
		this.maxBarSpacing = 50;

		// Computed values (cached)
		this._barWidth = null;
		this._barsPerView = null;
	}

	/**
	 * Set data array reference
	 */
	setData(data) {
		// Timestamp anchors survive prepended history and retention trimming.
		const anchorIndex = Math.max(
			0,
			Math.min(this.timestamps.length - 1, Math.floor(this.logicalRange.from))
		);
		const anchorTime = this.timestamps[anchorIndex];
		const offset = this.logicalRange.from - anchorIndex;
		const width = this.getBarsInView();
		const previousLength = this.timestamps.length;
		this.data = data;
		if (data.length > 0 && !this.hasInitialized) {
			this.fitContent();
			this.hasInitialized = true;
		} else if (data.length > 0 && this.followingLive) {
			const shift = data.length - previousLength;
			this.setRange(this.logicalRange.from + shift, this.logicalRange.to + shift);
		} else if (data.length > 0 && anchorTime !== undefined) {
			let index = this.findIndexByTime(anchorTime);
			// The anchor may have expired; stay at the oldest retained candle.
			if (index < 0) index = 0;
			this.setRange(index + offset, index + offset + width);
		}
		this.timestamps = data.map((bar) => bar.time);
	}

	/**
	 * Update dimensions
	 */
	resize(width, rightMargin) {
		this.width = width;
		this.rightMargin = rightMargin || this.rightMargin;
		this.invalidateCache();
	}

	/**
	 * Get the chart area width (excluding margins)
	 */
	getChartWidth() {
		return this.width - this.rightMargin;
	}

	/**
	 * Calculate bar width based on current logical range
	 */
	getBarWidth() {
		if (this._barWidth === null) {
			const chartWidth = this.getChartWidth();
			const barsInView = Math.max(1, this.logicalRange.to - this.logicalRange.from);
			// Ensure minimum bar width and proper spacing
			const totalWidthPerBar = chartWidth / barsInView;
			this._barWidth = Math.max(1, totalWidthPerBar - this.barSpacing);
			// Cap maximum bar width for aesthetics
			this._barWidth = Math.min(this._barWidth, 50);
		}
		return this._barWidth;
	}

	/**
	 * Get total width per bar (including spacing)
	 */
	getBarTotalWidth() {
		const chartWidth = this.getChartWidth();
		const barsInView = Math.max(1, this.logicalRange.to - this.logicalRange.from);
		return chartWidth / barsInView;
	}

	/**
	 * Convert logical index to visual X coordinate
	 * This is the core transformation function
	 */
	indexToX(index) {
		const barTotalWidth = this.getBarTotalWidth();
		const relativeIndex = index - this.logicalRange.from;
		// Position at the center of the bar slot
		const x = (relativeIndex + 0.5) * barTotalWidth;

		return x;
	}

	/**
	 * Convert visual X coordinate to logical index
	 */
	xToIndex(x) {
		const barTotalWidth = this.getBarTotalWidth();
		const relativeIndex = x / barTotalWidth;
		return this.logicalRange.from + relativeIndex;
	}

	/**
	 * Convert timestamp to X coordinate
	 */
	timeToX(timestamp) {
		if (!timestamp || this.data.length === 0) {
			return null;
		}

		// Find the index for this timestamp
		const index = this.findIndexByTime(timestamp);
		if (index === -1) return null;

		return this.indexToX(index);
	}

	/**
	 * Find data index by timestamp (binary search)
	 */
	findIndexByTime(timestamp) {
		if (this.data.length === 0) return -1;

		let left = 0;
		let right = this.data.length - 1;

		while (left <= right) {
			const mid = Math.floor((left + right) / 2);
			const midTime = this.data[mid].time;

			if (midTime === timestamp) return mid;
			if (midTime < timestamp) left = mid + 1;
			else right = mid - 1;
		}

		return -1;
	}

	/**
	 * Set the logical range directly
	 */
	setLogicalRange(from, to) {
		this.followingLive = false;
		this.setRange(from, to);
	}

	setRange(from, to) {
		this.logicalRange.from = from;
		this.logicalRange.to = to;
		this.invalidateCache();
	}

	/**
	 * Scroll by a number of pixels
	 */
	scrollBy(deltaPixels) {
		if (deltaPixels !== 0) this.followingLive = false;
		const deltaLogical = deltaPixels / this.getBarTotalWidth();
		this.logicalRange.from -= deltaLogical;
		this.logicalRange.to -= deltaLogical;
		this.invalidateCache();
	}

	/**
	 * Zoom around a center point
	 * @param {number} scale - Scale factor (>1 zooms in, <1 zooms out)
	 * @param {number} centerX - X coordinate to zoom around
	 */
	zoom(scale, centerX = null) {
		const chartWidth = this.getChartWidth();
		const center = centerX !== null ? centerX : chartWidth / 2;

		// Convert center to logical coordinate
		const centerLogical = this.xToIndex(center);

		// Calculate new range width
		const currentWidth = this.logicalRange.to - this.logicalRange.from;
		const newWidth = currentWidth / scale;

		// Limit zoom levels
		const minBars = 10;
		const maxBars = Math.max(1000, this.data.length * 2);
		const clampedWidth = Math.max(minBars, Math.min(maxBars, newWidth));

		// Calculate how much to shift each side
		const widthDiff = currentWidth - clampedWidth;
		const leftRatio = (centerLogical - this.logicalRange.from) / currentWidth;
		const rightRatio = 1 - leftRatio;

		// Apply the zoom
		this.logicalRange.from += widthDiff * leftRatio;
		this.logicalRange.to -= widthDiff * rightRatio;

		this.invalidateCache();
	}

	/**
	 * Auto-scale to fit all data
	 */
	fitContent() {
		this.followingLive = true;
		if (this.data.length === 0) return;

		// Show a reasonable default view - last 100-200 bars with some padding
		const defaultBarsToShow = Math.min(150, this.data.length);
		const padding = 5; // Small padding on the right

		this.logicalRange.to = this.data.length - 1 + padding;
		this.logicalRange.from = Math.max(0, this.data.length - defaultBarsToShow);
		this.invalidateCache();
	}

	/**
	 * Scroll to the latest data
	 */
	scrollToRealtime() {
		this.followingLive = true;
		if (this.data.length === 0) return;

		const rangeWidth = this.logicalRange.to - this.logicalRange.from;
		const padding = rangeWidth * 0.05; // 5% padding on the right

		this.logicalRange.to = this.data.length - 1 + padding;
		this.logicalRange.from = this.logicalRange.to - rangeWidth;
		this.invalidateCache();
	}

	/**
	 * Get visible data points
	 * Returns data that should be rendered (including partial bars at edges)
	 */
	getVisibleData() {
		if (this.data.length === 0) {
			return {
				data: [],
				startIndex: 0,
				endIndex: 0,
				fromIndex: 0,
				toIndex: 0,
				logicalFrom: this.logicalRange.from,
				logicalTo: this.logicalRange.to
			};
		}

		// Expand range slightly for smooth scrolling
		const buffer = 2;
		const fromIndex = Math.floor(this.logicalRange.from - buffer);
		const toIndex = Math.ceil(this.logicalRange.to + buffer);

		// Clamp to actual data bounds
		const dataFromIndex = Math.max(0, fromIndex);
		const dataToIndex = Math.min(this.data.length - 1, toIndex);

		return {
			data: this.data.slice(dataFromIndex, dataToIndex + 1),
			startIndex: dataFromIndex, // For compatibility with indicators
			endIndex: dataToIndex, // For compatibility with indicators
			fromIndex: dataFromIndex, // Actual data start index
			toIndex: dataToIndex, // Actual data end index
			logicalFrom: this.logicalRange.from, // Can be negative
			logicalTo: this.logicalRange.to // Can exceed data length
		};
	}

	/**
	 * Check if an index is visible
	 */
	isIndexVisible(index) {
		return index >= this.logicalRange.from && index <= this.logicalRange.to;
	}

	/**
	 * Get the number of bars that fit in the current view
	 */
	getBarsInView() {
		return this.logicalRange.to - this.logicalRange.from;
	}

	/**
	 * Invalidate cached values
	 */
	invalidateCache() {
		this._barWidth = null;
		this._barsPerView = null;
	}

	/**
	 * Get time range of visible data
	 */
	getTimeRange() {
		const visible = this.getVisibleData();
		if (visible.data.length === 0) {
			return { from: null, to: null };
		}

		return {
			from: visible.data[0].time,
			to: visible.data[visible.data.length - 1].time
		};
	}

	/**
	 * Reset time scale to default state
	 */
	reset() {
		this.data = [];
		this.timestamps = [];
		this.followingLive = true;
		this.logicalRange = {
			from: 0,
			to: 100
		};
		this.hasInitialized = false;
		this.invalidateCache();
	}

	/**
	 * Set the number of visible bars
	 */
	setVisibleBarCount(barCount) {
		this.setRange(0, Math.max(1, barCount));
		this.scrollToRealtime();
	}
}
