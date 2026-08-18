/**
 * DataSeries.js
 *
 * Unified data management system like TradingView uses
 * Single source of truth for all chart data (candles, indicators, etc.)
 */

const chartDebugEnabled = import.meta.env?.DEV && import.meta.env?.VITE_CHART_DEBUG === 'true';
const debug = (...args) => {
	if (chartDebugEnabled) console.debug(...args);
};

export class DataSeries {
	constructor(options = {}) {
		this.maxLength = options.maxLength || 10080; // 1 week of minute data

		// Main data array - each element contains ALL data for that timestamp
		// This is how TradingView does it - one array, each bar has all values
		this.data = [];

		// Index by timestamp for fast lookups
		this.timeIndex = new Map();

		// Track what fields exist in the data
		this.fields = new Set(['time', 'open', 'high', 'low', 'close', 'volume']);

		// Callbacks for data updates
		this.updateCallbacks = [];
	}

	/**
	 * Get bars array (alias for data)
	 */
	get bars() {
		return this.data;
	}

	/**
	 * Get a bar by timestamp
	 */
	getBarByTime(time) {
		const index = this.timeIndex.get(time);
		return index !== undefined ? this.data[index] : null;
	}

	/**
	 * Load multiple bars at once (bulk load)
	 */
	loadBars(bars, autoFillGaps = false) {
		debug('[DataSeries.loadBars] Loading', bars.length, 'bars, autoFillGaps:', autoFillGaps);

		// Log first few bars to see their timestamps
		if (bars.length > 0) {
			debug(
				'[DataSeries.loadBars] First 5 bars:',
				bars.slice(0, 5).map((b) => ({
					time: b.time,
					date: new Date(b.time).toISOString(),
					open: b.open,
					close: b.close
				}))
			);
			debug(
				'[DataSeries.loadBars] Last 5 bars:',
				bars.slice(-5).map((b) => ({
					time: b.time,
					date: new Date(b.time).toISOString(),
					open: b.open,
					close: b.close
				}))
			);
		}

		// Clear existing data
		this.data = [];
		this.timeIndex.clear();
		this.fields.clear();
		this.fields.add('time');
		this.fields.add('open');
		this.fields.add('high');
		this.fields.add('low');
		this.fields.add('close');
		this.fields.add('volume');

		// Add all bars
		bars.forEach((bar) => this.addBar(bar));

		// Check for time gaps after adding
		debug('[DataSeries.loadBars] After adding bars, data length:', this.data.length);
		if (this.data.length > 1) {
			const gaps = [];
			for (let i = 1; i < Math.min(10, this.data.length); i++) {
				const gap = this.data[i].time - this.data[i - 1].time;
				if (gap !== 60000) {
					// Not exactly 1 minute
					gaps.push({
						index: i,
						gap: gap / 1000 / 60, // Convert to minutes
						from: new Date(this.data[i - 1].time).toISOString(),
						to: new Date(this.data[i].time).toISOString()
					});
				}
			}
			if (gaps.length > 0) {
				console.warn('[DataSeries.loadBars] Found time gaps:', JSON.stringify(gaps, null, 2));
			}
		}

		// Auto-fill gaps if enabled and we have enough data
		if (autoFillGaps && this.data.length > 1) {
			debug('[DataSeries.loadBars] Calling fillGaps...');
			this.fillGaps(60000); // Fill 1-minute gaps
		}
	}

	/**
	 * Update the last bar (for real-time updates)
	 */
	updateLastBar(bar) {
		if (this.data.length === 0) {
			return this.addBar(bar);
		}

		const barTime = bar.time || bar.openTime || bar.candle_open_time;

		// Find the bar with this timestamp (might not be the last one if messages arrived out of order)
		let targetBar = null;
		let targetIndex = -1;

		// Check if we already have this bar
		const existingIndex = this.timeIndex.get(barTime);
		if (existingIndex !== undefined) {
			targetBar = this.data[existingIndex];
			targetIndex = existingIndex;
		}

		// Check if this is an update to an existing bar
		if (targetBar) {
			// Update the existing bar
			targetBar.open = bar.open;
			targetBar.high = Math.max(targetBar.high, bar.high);
			targetBar.low = Math.min(targetBar.low, bar.low);
			targetBar.close = bar.close;
			targetBar.volume = bar.volume || targetBar.volume || 0;

			// Update indicators if provided
			if (bar.tapeSpeed !== undefined) targetBar.tapeSpeed = bar.tapeSpeed;
			if (bar.openInterest !== undefined) targetBar.openInterest = bar.openInterest;
			if (bar.perpImbalance !== undefined) targetBar.perpImbalance = bar.perpImbalance;
			if (bar.relativePerpImbalance !== undefined)
				targetBar.relativePerpImbalance = bar.relativePerpImbalance;
			if (bar.premium !== undefined) targetBar.premium = bar.premium;
			if (bar.premiumScore !== undefined) targetBar.premiumScore = bar.premiumScore;
			if (bar.buyLiquidations !== undefined) targetBar.buyLiquidations = bar.buyLiquidations;
			if (bar.sellLiquidations !== undefined) targetBar.sellLiquidations = bar.sellLiquidations;
			if (bar.buyLiquidationEvent !== undefined)
				targetBar.buyLiquidationEvent = bar.buyLiquidationEvent;
			if (bar.sellLiquidationEvent !== undefined)
				targetBar.sellLiquidationEvent = bar.sellLiquidationEvent;

			this.notifyUpdate('updateBar', targetIndex);
			return targetIndex;
		} else {
			// This is a new bar
			return this.addBar(bar);
		}
	}

	/**
	 * Add or update a bar with OHLCV data
	 */
	addBar(bar) {
		const time = bar.time || bar.openTime || bar.candle_open_time;
		if (!time) {
			console.warn('[DataSeries.addBar] Bar has no time:', bar);
			return null;
		}

		const existingIndex = this.timeIndex.get(time);
		if (existingIndex !== undefined) {
			// Update existing bar
			const existingBar = this.data[existingIndex];
			existingBar.open = bar.open;
			existingBar.high = bar.high;
			existingBar.low = bar.low;
			existingBar.close = bar.close;
			existingBar.volume = bar.volume || existingBar.volume || 0;

			// Update indicator values if provided
			if (bar.tapeSpeed !== undefined) existingBar.tapeSpeed = bar.tapeSpeed;
			if (bar.openInterest !== undefined) existingBar.openInterest = bar.openInterest;
			if (bar.perpImbalance !== undefined) existingBar.perpImbalance = bar.perpImbalance;
			if (bar.relativePerpImbalance !== undefined)
				existingBar.relativePerpImbalance = bar.relativePerpImbalance;
			if (bar.premium !== undefined) existingBar.premium = bar.premium;
			if (bar.premiumScore !== undefined) existingBar.premiumScore = bar.premiumScore;
			if (bar.buyLiquidations !== undefined) existingBar.buyLiquidations = bar.buyLiquidations;
			if (bar.sellLiquidations !== undefined) existingBar.sellLiquidations = bar.sellLiquidations;
			if (bar.buyLiquidationEvent !== undefined)
				existingBar.buyLiquidationEvent = bar.buyLiquidationEvent;
			if (bar.sellLiquidationEvent !== undefined)
				existingBar.sellLiquidationEvent = bar.sellLiquidationEvent;
			if (bar.vwap !== undefined) existingBar.vwap = bar.vwap;
			if (bar.bandStd !== undefined) existingBar.bandStd = bar.bandStd;
			if (bar.upperBand !== undefined) existingBar.upperBand = bar.upperBand;
			if (bar.lowerBand !== undefined) existingBar.lowerBand = bar.lowerBand;
			if (bar.innerUpperBand !== undefined) existingBar.innerUpperBand = bar.innerUpperBand;
			if (bar.innerLowerBand !== undefined) existingBar.innerLowerBand = bar.innerLowerBand;

			this.notifyUpdate('updateBar', existingIndex);
			return existingIndex;
		}

		// New bar - preserve all indicator values from the input bar
		const newBar = {
			time,
			open: bar.open,
			high: bar.high,
			low: bar.low,
			close: bar.close,
			volume: bar.volume || 0,
			// Preserve indicator values if they exist, otherwise null
			tapeSpeed: bar.tapeSpeed !== undefined ? bar.tapeSpeed : null,
			openInterest: bar.openInterest !== undefined ? bar.openInterest : null,
			perpImbalance: bar.perpImbalance !== undefined ? bar.perpImbalance : null,
			relativePerpImbalance:
				bar.relativePerpImbalance !== undefined ? bar.relativePerpImbalance : null,
			premium: bar.premium !== undefined ? bar.premium : null,
			premiumScore: bar.premiumScore !== undefined ? bar.premiumScore : null,
			buyLiquidations: bar.buyLiquidations !== undefined ? bar.buyLiquidations : null,
			sellLiquidations: bar.sellLiquidations !== undefined ? bar.sellLiquidations : null,
			buyLiquidationEvent: bar.buyLiquidationEvent !== undefined ? bar.buyLiquidationEvent : null,
			sellLiquidationEvent:
				bar.sellLiquidationEvent !== undefined ? bar.sellLiquidationEvent : null,
			vwap: bar.vwap !== undefined ? bar.vwap : null,
			bandStd: bar.bandStd !== undefined ? bar.bandStd : null,
			upperBand: bar.upperBand !== undefined ? bar.upperBand : null,
			lowerBand: bar.lowerBand !== undefined ? bar.lowerBand : null,
			innerUpperBand: bar.innerUpperBand !== undefined ? bar.innerUpperBand : null,
			innerLowerBand: bar.innerLowerBand !== undefined ? bar.innerLowerBand : null
		};

		let insertionIndex;
		const lastBar = this.data[this.data.length - 1];
		if (!lastBar || time >= lastBar.time) {
			this.data.push(newBar);
			insertionIndex = this.data.length - 1;
			this.timeIndex.set(time, insertionIndex);
		} else {
			insertionIndex = this.findInsertIndex(time);
			this.data.splice(insertionIndex, 0, newBar);
			this.rebuildTimeIndex();
			insertionIndex = this.timeIndex.get(time);
		}

		// Track fields that have values
		Object.keys(newBar).forEach((key) => {
			if (newBar[key] !== null && newBar[key] !== undefined) {
				this.fields.add(key);
			}
		});

		if (this.data.length > this.maxLength) {
			this.data.shift();
			this.rebuildTimeIndex();
			insertionIndex = this.timeIndex.get(time);
		}

		this.notifyUpdate('newBar', insertionIndex ?? -1);
		return insertionIndex ?? -1;
	}

	/**
	 * Update indicator value for a specific bar
	 */
	updateIndicator(time, indicatorName, value) {
		const index = this.timeIndex.get(time);
		if (index === undefined) {
			// Don't create placeholder bars for indicator-only updates
			// The candle must exist first before we can add indicators to it
			console.warn(
				`[DataSeries] Cannot update ${indicatorName} - no candle exists at time ${time}`
			);
			return -1;
		}

		// Update existing bar
		this.data[index][indicatorName] = value;
		this.fields.add(indicatorName);

		this.notifyUpdate('updateIndicator', index);
		return index;
	}

	/**
	 * Batch update multiple indicators for a bar
	 */
	updateIndicators(time, indicators) {
		const index = this.timeIndex.get(time);
		if (index === undefined) return null;

		const bar = this.data[index];
		Object.assign(bar, indicators);

		// Track new fields
		Object.keys(indicators).forEach((key) => this.fields.add(key));

		this.notifyUpdate('updateIndicators', index);
		return index;
	}

	/**
	 * Get bar by index
	 */
	getBar(index) {
		return this.data[index] || null;
	}

	getLastBar() {
		return this.data[this.data.length - 1] || null;
	}

	/**
	 * Get visible bars for a time range
	 */
	getVisibleBars(startTime, endTime) {
		if (!startTime || !endTime) return this.data;

		return this.data.filter((bar) => bar.time >= startTime && bar.time <= endTime);
	}

	/**
	 * Get data for a specific indicator
	 */
	getIndicatorData(indicatorName) {
		return this.data
			.filter((bar) => bar[indicatorName] !== null && bar[indicatorName] !== undefined)
			.map((bar) => ({
				time: bar.time,
				value: bar[indicatorName]
			}));
	}

	/**
	 * Clear all data
	 */
	clear() {
		this.data = [];
		this.timeIndex.clear();
		this.notifyUpdate('clear', -1);
	}

	/**
	 * Load historical data
	 */
	loadHistoricalData(bars) {
		this.clear();

		// Sort by time
		bars.sort((a, b) => {
			const timeA = a.time || a.candle_open_time || 0;
			const timeB = b.time || b.candle_open_time || 0;
			return timeA - timeB;
		});

		// Add each bar
		bars.forEach((bar) => {
			const time = bar.time || bar.candle_open_time || bar.candle?.time;
			if (!time) return;

			const dataBar = {
				time,
				// OHLCV from candle
				open: bar.candle?.open || bar.open,
				high: bar.candle?.high || bar.high,
				low: bar.candle?.low || bar.low,
				close: bar.candle?.close || bar.close,
				volume: bar.candle?.volume || bar.volume || 0,
				// Indicators
				tapeSpeed: bar.tape?.number_of_trades || bar.tape_speed || null,
				openInterest: bar.imbalance?.open_interest || bar.open_interest || null,
				perpImbalance: bar.imbalance?.perp_imbalance || bar.perp_imbalance || null,
				premium: bar.premium?.basis_bps ?? bar.premium ?? null,
				premiumScore: bar.premium?.normalized_score ?? bar.premiumScore ?? null,
				buyLiquidations: bar.liquidations?.buy_liquidations ?? bar.buyLiquidations ?? null,
				sellLiquidations: bar.liquidations?.sell_liquidations ?? bar.sellLiquidations ?? null,
				buyLiquidationEvent: bar.buyLiquidationEvent ?? null,
				sellLiquidationEvent: bar.sellLiquidationEvent ?? null,
				// Bands
				vwap: bar.bands?.vwap || null,
				bandStd: bar.bands?.std ?? null,
				upperBand: bar.bands?.outer_upper || null,
				lowerBand: bar.bands?.outer_lower || null,
				innerUpperBand: bar.bands?.inner_upper || null,
				innerLowerBand: bar.bands?.inner_lower || null
			};

			this.data.push(dataBar);
			this.timeIndex.set(time, this.data.length - 1);

			// Track fields
			Object.keys(dataBar).forEach((key) => {
				if (dataBar[key] !== null) this.fields.add(key);
			});
		});

		// Trim to max length
		if (this.data.length > this.maxLength) {
			this.data = this.data.slice(-this.maxLength);
			this.rebuildTimeIndex();
		}

		this.notifyUpdate('loadHistorical', -1);
	}

	/**
	 * Find correct insertion index for a timestamp
	 */
	findInsertIndex(time) {
		// Binary search for insertion point
		let left = 0;
		let right = this.data.length;

		while (left < right) {
			const mid = Math.floor((left + right) / 2);
			if (this.data[mid].time < time) {
				left = mid + 1;
			} else {
				right = mid;
			}
		}

		return left;
	}

	/**
	 * Rebuild time index after modifications
	 */
	rebuildTimeIndex() {
		this.timeIndex.clear();
		this.data.forEach((bar, index) => {
			this.timeIndex.set(bar.time, index);
		});
	}

	/**
	 * Fill gaps in data with placeholder candles
	 */
	fillGaps(intervalMs = 60000) {
		if (this.data.length < 2) return;

		const filledData = [];
		let lastBar = this.data[0];
		filledData.push(lastBar);

		for (let i = 1; i < this.data.length; i++) {
			const currentBar = this.data[i];
			const timeDiff = currentBar.time - lastBar.time;

			// If there's a gap larger than 1.5 intervals, fill it with placeholder candles
			if (timeDiff > intervalMs * 1.5) {
				const gapsToFill = Math.floor(timeDiff / intervalMs) - 1;

				for (let j = 1; j <= gapsToFill; j++) {
					const gapTime = lastBar.time + j * intervalMs;
					// Create a placeholder bar with the previous close as OHLC
					const placeholderBar = {
						time: gapTime,
						open: lastBar.close,
						high: lastBar.close,
						low: lastBar.close,
						close: lastBar.close,
						volume: 0,
						isPlaceholder: true,
						// Preserve indicator values as null or copy from previous
						tapeSpeed: null,
						openInterest: lastBar.openInterest, // Carry forward OI
						perpImbalance: null,
						relativePerpImbalance: null,
						premium: lastBar.premium, // Carry forward premium
						premiumScore: lastBar.premiumScore,
						buyLiquidations: lastBar.buyLiquidations,
						sellLiquidations: lastBar.sellLiquidations,
						buyLiquidationEvent: null,
						sellLiquidationEvent: null,
						vwap: lastBar.vwap,
						bandStd: lastBar.bandStd,
						upperBand: lastBar.upperBand,
						lowerBand: lastBar.lowerBand,
						innerUpperBand: lastBar.innerUpperBand,
						innerLowerBand: lastBar.innerLowerBand
					};
					filledData.push(placeholderBar);
				}
			}

			filledData.push(currentBar);
			lastBar = currentBar;
		}

		this.data = filledData;
		this.rebuildTimeIndex();
	}

	/**
	 * Register callback for data updates
	 */
	onUpdate(callback) {
		this.updateCallbacks.push(callback);
		return () => {
			const index = this.updateCallbacks.indexOf(callback);
			if (index > -1) {
				this.updateCallbacks.splice(index, 1);
			}
		};
	}

	/**
	 * Notify listeners of updates
	 */
	notifyUpdate(type, index) {
		this.updateCallbacks.forEach((callback) => {
			callback(type, index, this);
		});
	}

	/**
	 * Get data length
	 */
	get length() {
		return this.data.length;
	}

	/**
	 * Get time range
	 */
	getTimeRange() {
		if (this.data.length === 0) {
			return { start: null, end: null };
		}
		return {
			start: this.data[0].time,
			end: this.data[this.data.length - 1].time
		};
	}
}
