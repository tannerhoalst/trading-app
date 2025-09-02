/**
 * Timeframe Aggregator - Converts 1-minute candles to higher timeframes
 * Aggregates OHLCV data and all indicators properly
 */

export const TIMEFRAMES = {
	'15s': 15,    // 15 seconds (sub-minute, will need special handling)
	'1m': 60,     // 1 minute (base timeframe)
	'5m': 300,    // 5 minutes
	'15m': 900,   // 15 minutes
	'30m': 1800,  // 30 minutes
	'1h': 3600,   // 1 hour
	'4h': 14400,  // 4 hours
	'1d': 86400   // 1 day
};

/**
 * Get the start of the interval for a given timestamp and timeframe
 * @param {number} timestamp - Unix timestamp in milliseconds
 * @param {string} timeframe - Timeframe string (e.g., '5m', '1h')
 * @returns {number} Start of interval timestamp in milliseconds
 */
export function getIntervalStart(timestamp, timeframe) {
	const seconds = TIMEFRAMES[timeframe];
	const timestampSec = Math.floor(timestamp / 1000);
	const intervalStart = Math.floor(timestampSec / seconds) * seconds;
	return intervalStart * 1000;
}

/**
 * Aggregate 1-minute candles into higher timeframe candles
 * @param {Array} minuteCandles - Array of 1-minute candles with indicators
 * @param {string} targetTimeframe - Target timeframe (e.g., '5m', '1h')
 * @returns {Array} Aggregated candles for the target timeframe
 */
export function aggregateCandles(minuteCandles, targetTimeframe) {
	if (!minuteCandles || minuteCandles.length === 0) {
		return [];
	}

	// For 1-minute timeframe, return as-is
	if (targetTimeframe === '1m') {
		return minuteCandles;
	}

	// For 15-second timeframe, we need to interpolate (backend only provides 1m)
	if (targetTimeframe === '15s') {
		// For now, return 1m data - proper 15s implementation would need backend support
		console.warn('15-second timeframe requires backend support, showing 1m data');
		return minuteCandles;
	}

	const intervalMs = TIMEFRAMES[targetTimeframe] * 1000;
	const aggregatedMap = new Map();

	for (const candle of minuteCandles) {
		const intervalStart = getIntervalStart(candle.time, targetTimeframe);
		
		if (!aggregatedMap.has(intervalStart)) {
			// Initialize new aggregated candle
			aggregatedMap.set(intervalStart, {
				time: intervalStart,
				open: candle.open,
				high: candle.high,
				low: candle.low,
				close: candle.close,
				volume: candle.volume || 0,
				
				// Indicators - will be aggregated
				tapeSpeed: candle.tapeSpeed || 0,  // Sum of trades
				openInterest: candle.openInterest || 0,  // Take last value
				perpImbalance: candle.perpImbalance || 0,  // Sum for period
				relativePerpImbalance: 0,  // Will recalculate
				premium: candle.premium || null,  // Average
				premiumCount: candle.premium ? 1 : 0,  // Count for averaging
				
				// Deviation bands - take last values
				vwap: candle.vwap,
				upperBand: candle.upperBand,
				lowerBand: candle.lowerBand,
				innerUpperBand: candle.innerUpperBand,
				innerLowerBand: candle.innerLowerBand,
				
				// Track constituent candles for proper aggregation
				candleCount: 1,
				perpImbalanceValues: [candle.perpImbalance || 0],
				relativePerpImbalanceValues: [candle.relativePerpImbalance || 0]
			});
		} else {
			// Update existing aggregated candle
			const agg = aggregatedMap.get(intervalStart);
			
			// OHLC aggregation
			agg.high = Math.max(agg.high, candle.high);
			agg.low = Math.min(agg.low, candle.low);
			agg.close = candle.close;  // Last close
			agg.volume += (candle.volume || 0);
			
			// Tape speed - sum all trades in the period
			agg.tapeSpeed += (candle.tapeSpeed || 0);
			
			// Open Interest - take the last value in the period
			if (candle.openInterest !== undefined && candle.openInterest !== null) {
				agg.openInterest = candle.openInterest;
			}
			
			// Perp Imbalance - sum for the period
			if (candle.perpImbalance !== undefined && candle.perpImbalance !== null) {
				agg.perpImbalance += candle.perpImbalance;
				agg.perpImbalanceValues.push(candle.perpImbalance);
			}
			
			// Relative Perp Imbalance - average for the period (already normalized -1 to 1)
			if (candle.relativePerpImbalance !== undefined && candle.relativePerpImbalance !== null) {
				agg.relativePerpImbalanceValues.push(candle.relativePerpImbalance);
			}
			
			// Premium - average over the period
			if (candle.premium !== undefined && candle.premium !== null) {
				if (agg.premium === null) {
					agg.premium = candle.premium;
					agg.premiumCount = 1;
				} else {
					// Running average
					agg.premium = ((agg.premium * agg.premiumCount) + candle.premium) / (agg.premiumCount + 1);
					agg.premiumCount++;
				}
			}
			
			// Deviation bands - take last values
			if (candle.vwap !== undefined) agg.vwap = candle.vwap;
			if (candle.upperBand !== undefined) agg.upperBand = candle.upperBand;
			if (candle.lowerBand !== undefined) agg.lowerBand = candle.lowerBand;
			if (candle.innerUpperBand !== undefined) agg.innerUpperBand = candle.innerUpperBand;
			if (candle.innerLowerBand !== undefined) agg.innerLowerBand = candle.innerLowerBand;
			
			agg.candleCount++;
		}
	}

	// Convert map to array and sort by time
	const aggregated = Array.from(aggregatedMap.values())
		.map(agg => {
			// Clean up temporary fields and finalize calculations
			delete agg.premiumCount;
			delete agg.candleCount;
			
			// Calculate relative perp imbalance as average of normalized values
			// This maintains the -1 to 1 scale properly
			if (agg.relativePerpImbalanceValues && agg.relativePerpImbalanceValues.length > 0) {
				// Average the already normalized values
				const sum = agg.relativePerpImbalanceValues.reduce((a, b) => a + b, 0);
				agg.relativePerpImbalance = sum / agg.relativePerpImbalanceValues.length;
				// Clamp to -1 to 1 range just to be safe
				agg.relativePerpImbalance = Math.max(-1, Math.min(1, agg.relativePerpImbalance));
			}
			delete agg.perpImbalanceValues;
			delete agg.relativePerpImbalanceValues;
			
			return agg;
		})
		.sort((a, b) => a.time - b.time);

	return aggregated;
}

/**
 * Get visible range for a timeframe
 * @param {string} timeframe - Timeframe string
 * @returns {number} Default number of bars to show
 */
export function getDefaultVisibleBars(timeframe) {
	const defaults = {
		'15s': 400,
		'1m': 200,
		'5m': 150,
		'15m': 100,
		'30m': 80,
		'1h': 60,
		'4h': 40,
		'1d': 30
	};
	return defaults[timeframe] || 100;
}

/**
 * Format timeframe label for display
 * @param {string} timeframe - Timeframe string
 * @returns {string} Formatted label
 */
export function formatTimeframeLabel(timeframe) {
	const labels = {
		'15s': '15 Seconds',
		'1m': '1 Minute',
		'5m': '5 Minutes',
		'15m': '15 Minutes',
		'30m': '30 Minutes',
		'1h': '1 Hour',
		'4h': '4 Hours',
		'1d': '1 Day'
	};
	return labels[timeframe] || timeframe;
}