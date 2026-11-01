import { TRADE_DELTA_FIELDS } from '../indicators/rollingCvd.js';
import { openInterestCandle } from '../indicators/openInterest.js';
import { mergePremiumAverage } from '../indicators/premium.js';

export const TIMEFRAMES = {
	'1m': 60,
	'5m': 300,
	'15m': 900,
	'30m': 1800,
	'1h': 3600,
	'4h': 14400,
	'1d': 86400
};

export const DEFAULT_TIMEFRAME = '5m';

const CLOSING_FIELDS = ['perpCvd', 'spotCvd'];

export function getIntervalStart(timestamp, timeframe) {
	const seconds = TIMEFRAMES[timeframe];
	if (!seconds) throw new Error(`Unsupported timeframe: ${timeframe}`);
	return Math.floor(Math.floor(timestamp / 1000) / seconds) * seconds * 1000;
}

export function aggregateCandles(minuteCandles, targetTimeframe) {
	if (!Array.isArray(minuteCandles) || minuteCandles.length === 0) return [];
	if (targetTimeframe === '1m') return minuteCandles;
	const grouped = new Map();
	for (const candle of minuteCandles) {
		const time = getIntervalStart(candle.time, targetTimeframe);
		const current = grouped.get(time);
		if (!current) {
			const aggregate = {
				time,
				open: candle.open,
				high: candle.high,
				low: candle.low,
				close: candle.close,
				volume: candle.volume || 0
			};
			aggregate.bandInputPartial = candle.time !== time;
			for (const field of CLOSING_FIELDS) aggregate[field] = candle[field] ?? null;
			for (const field of TRADE_DELTA_FIELDS) aggregate[field] = candle[field] ?? null;
			aggregate.deltaComplete = candle.deltaComplete === true && candle.time === time;
			if (candle.time !== time) {
				aggregate.perpVolume = null;
				aggregate.spotVolume = null;
			}
			aggregate.openInterestOhlc = openInterestCandle(candle);
			aggregate.openInterest = aggregate.openInterestOhlc?.close ?? null;
			aggregate.fundingRate = candle.fundingRate ?? null;
			aggregate.fundingVenues = candle.fundingVenues ?? 0;
			mergePremiumAverage(aggregate, candle);
			aggregate.premiumIntervalMs = TIMEFRAMES[targetTimeframe] * 1000;
			aggregate.premiumCoverageChanged ||= candle.time !== time;
			aggregate.liquidations = candle.liquidations ?? null;
			aggregate.longLiquidations = candle.longLiquidations ?? null;
			aggregate.shortLiquidations = candle.shortLiquidations ?? null;
			aggregate.liquidationVenues = candle.liquidationVenues ?? 0;
			aggregate.liquidationPartial =
				candle.liquidationPartial !== false ||
				candle.liquidations == null ||
				candle.longLiquidations == null ||
				candle.shortLiquidations == null ||
				candle.time !== time;
			aggregate.lastMinute = candle.time;
			grouped.set(time, aggregate);
			continue;
		}
		current.deltaComplete &&= candle.deltaComplete === true && candle.time === current.deltaEndTime;
		current.deltaEndTime = candle.deltaEndTime;
		// A pressure denominator must cover exactly the same minutes as its delta.
		for (const field of ['perpVolume', 'spotVolume']) {
			current[field] =
				Number.isFinite(current[field]) &&
				Number.isFinite(candle[field]) &&
				candle.time === current.lastMinute + 60_000
					? current[field] + candle[field]
					: null;
		}
		for (const field of ['perpDelta', 'spotDelta', 'tradeCount']) {
			if (Number.isFinite(candle[field])) current[field] = (current[field] ?? 0) + candle[field];
		}
		const oi = openInterestCandle(candle);
		if (oi) {
			current.openInterest = oi.close;
			const previous = current.openInterestOhlc;
			current.openInterestOhlc = previous
				? {
						coverage_complete: true,
						open: previous.open,
						high: Math.max(previous.high, oi.high),
						low: Math.min(previous.low, oi.low),
						close: oi.close
					}
				: oi;
		}
		current.high = Math.max(current.high, candle.high);
		current.bandInputPartial ||= candle.time - current.lastMinute !== 60_000;
		current.low = Math.min(current.low, candle.low);
		current.close = candle.close;
		current.volume += candle.volume || 0;
		current.fundingRate = candle.fundingRate ?? null;
		current.fundingVenues = candle.fundingVenues ?? 0;
		mergePremiumAverage(current, candle);
		current.premiumCoverageChanged ||= candle.time !== current.lastMinute + 60_000;
		if (Number.isFinite(candle.liquidations))
			current.liquidations = (current.liquidations ?? 0) + candle.liquidations;
		for (const field of ['longLiquidations', 'shortLiquidations']) {
			if (Number.isFinite(candle[field])) current[field] = (current[field] ?? 0) + candle[field];
		}
		current.liquidationVenues |= candle.liquidationVenues ?? 0;
		current.liquidationPartial ||=
			candle.liquidationPartial !== false ||
			candle.liquidations == null ||
			candle.longLiquidations == null ||
			candle.shortLiquidations == null ||
			candle.time - current.lastMinute !== 60_000;
		current.lastMinute = candle.time;
		// Preserve missing closing observations.
		for (const field of CLOSING_FIELDS) current[field] = candle[field] ?? null;
	}
	const latestBucket = Math.max(...grouped.keys());
	for (const aggregate of grouped.values()) {
		if (
			aggregate.time < latestBucket &&
			aggregate.lastMinute < aggregate.time + TIMEFRAMES[targetTimeframe] * 1000 - 60_000
		) {
			aggregate.bandInputPartial = true;
			aggregate.premiumCoverageChanged = true;
			aggregate.deltaComplete = false;
			aggregate.perpVolume = null;
			aggregate.spotVolume = null;
		}
		delete aggregate.lastMinute;
	}
	return Array.from(grouped.values()).sort((left, right) => left.time - right.time);
}

export function getDefaultVisibleBars(timeframe) {
	return (
		{ '1m': 200, '5m': 150, '15m': 100, '30m': 80, '1h': 60, '4h': 40, '1d': 30 }[timeframe] || 100
	);
}

export function formatTimeframeLabel(timeframe) {
	return (
		{
			'1m': '1 Minute',
			'5m': '5 Minutes',
			'15m': '15 Minutes',
			'30m': '30 Minutes',
			'1h': '1 Hour',
			'4h': '4 Hours',
			'1d': '1 Day'
		}[timeframe] || timeframe
	);
}
