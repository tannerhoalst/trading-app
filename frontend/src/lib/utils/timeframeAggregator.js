/**
 * Timeframe Aggregator - Converts 1-minute candles to higher timeframes
 * Aggregates OHLCV data and all indicators properly
 */

export const TIMEFRAMES = {
	'1m': 60, // 1 minute (base timeframe)
	'5m': 300, // 5 minutes
	'15m': 900, // 15 minutes
	'30m': 1800, // 30 minutes
	'1h': 3600, // 1 hour
	'4h': 14400, // 4 hours
	'1d': 86400 // 1 day
};

export const DEFAULT_TIMEFRAME = '5m';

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
				tapeSpeed: candle.tapeSpeed ?? null,
				openInterest: candle.openInterest ?? null,
				perpImbalance: candle.perpImbalance ?? null,
				relativePerpImbalance: candle.relativePerpImbalance ?? null,
				premium: candle.premium ?? null,
				premiumScore: candle.premiumScore ?? null,
				buyLiquidations: candle.buyLiquidations ?? null,
				sellLiquidations: candle.sellLiquidations ?? null,
				buyLiquidationEvent: candle.buyLiquidationEvent ?? null,
				sellLiquidationEvent: candle.sellLiquidationEvent ?? null,

				// Deviation bands - take last values
				vwap: candle.vwap,
				bandStd: candle.bandStd,
				upperBand: candle.upperBand,
				lowerBand: candle.lowerBand,
				innerUpperBand: candle.innerUpperBand,
				innerLowerBand: candle.innerLowerBand,

				// Track constituent candles for proper aggregation
				candleCount: 1,
				tapeSpeedCount: candle.tapeSpeed == null ? 0 : 1
			});
		} else {
			// Update existing aggregated candle
			const agg = aggregatedMap.get(intervalStart);

			// OHLC aggregation
			agg.high = Math.max(agg.high, candle.high);
			agg.low = Math.min(agg.low, candle.low);
			agg.close = candle.close; // Last close
			agg.volume += candle.volume || 0;

			// Tape speed - sum all trades in the period
			if (candle.tapeSpeed !== undefined && candle.tapeSpeed !== null) {
				agg.tapeSpeed = (agg.tapeSpeed ?? 0) + candle.tapeSpeed;
				agg.tapeSpeedCount++;
			}

			// Open Interest - take the last value in the period
			if (candle.openInterest !== undefined && candle.openInterest !== null) {
				agg.openInterest = candle.openInterest;
			}

			// Flow heat is a rolling state observation, so the last available value is authoritative.
			if (candle.perpImbalance !== undefined && candle.perpImbalance !== null) {
				agg.perpImbalance = candle.perpImbalance;
			}

			// The bounded render score follows the same last-observation rule.
			if (candle.relativePerpImbalance !== undefined && candle.relativePerpImbalance !== null) {
				agg.relativePerpImbalance = candle.relativePerpImbalance;
			}

			// Premium is a close-state basis observation; the last value is authoritative.
			if (candle.premium !== undefined && candle.premium !== null) {
				agg.premium = candle.premium;
			}
			if (candle.premiumScore !== undefined && candle.premiumScore !== null) {
				agg.premiumScore = candle.premiumScore;
			}

			// Liquidation totals are cumulative session state, so the closing observation is used.
			if (candle.buyLiquidations !== undefined && candle.buyLiquidations !== null) {
				agg.buyLiquidations = candle.buyLiquidations;
			}
			if (candle.sellLiquidations !== undefined && candle.sellLiquidations !== null) {
				agg.sellLiquidations = candle.sellLiquidations;
			}
			if (candle.buyLiquidationEvent !== undefined && candle.buyLiquidationEvent !== null) {
				agg.buyLiquidationEvent = (agg.buyLiquidationEvent ?? 0) + candle.buyLiquidationEvent;
			}
			if (candle.sellLiquidationEvent !== undefined && candle.sellLiquidationEvent !== null) {
				agg.sellLiquidationEvent = (agg.sellLiquidationEvent ?? 0) + candle.sellLiquidationEvent;
			}

			// Deviation bands - take last values
			if (candle.vwap !== undefined) agg.vwap = candle.vwap;
			if (candle.bandStd !== undefined) agg.bandStd = candle.bandStd;
			if (candle.upperBand !== undefined) agg.upperBand = candle.upperBand;
			if (candle.lowerBand !== undefined) agg.lowerBand = candle.lowerBand;
			if (candle.innerUpperBand !== undefined) agg.innerUpperBand = candle.innerUpperBand;
			if (candle.innerLowerBand !== undefined) agg.innerLowerBand = candle.innerLowerBand;

			agg.candleCount++;
		}
	}

	// Convert map to array and sort by time
	const aggregated = Array.from(aggregatedMap.values())
		.map((agg) => {
			// Clean up temporary fields and finalize calculations
			delete agg.candleCount;
			delete agg.tapeSpeedCount;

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
