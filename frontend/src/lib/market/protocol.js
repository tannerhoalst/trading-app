import { toEpochMilliseconds } from '../shared/timestamp.js';
import { tradeDeltaToBar } from '../indicators/rollingCvd.js';
import { openInterestCandle } from '../indicators/openInterest.js';
export const SUPPORTED_SCHEMA_VERSION = 15;

export function parseMarketMessage(raw) {
	let payload;
	try {
		payload = typeof raw === 'string' ? JSON.parse(raw) : JSON.parse(String(raw));
	} catch (error) {
		throw new Error(`Invalid WebSocket JSON: ${error.message}`, { cause: error });
	}
	if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
		throw new Error('WebSocket payload must be a JSON object');
	}
	if (typeof payload.type !== 'string' || payload.type.length === 0) {
		throw new Error('WebSocket payload is missing its type discriminator');
	}
	if (payload.schema_version !== undefined && payload.schema_version !== SUPPORTED_SCHEMA_VERSION) {
		throw new Error(`Unsupported WebSocket schema v${payload.schema_version}`);
	}
	return payload;
}

const PROFILE_SOURCES = new Set([
	'aggregate_btc_open_interest_and_oi_weighted_perp_price',
	'aggregate_base_open_interest_and_oi_weighted_perp_price'
]);

export function openInterestProfileMessageToState(payload) {
	if (payload?.type !== 'open_interest_profile') return null;
	const acceptedCoverage = new Set([
		'locally_observed',
		'exchange_backfilled_and_live',
		'archive_sampled_and_locally_observed'
	]);
	if (!PROFILE_SOURCES.has(payload.source) || !acceptedCoverage.has(payload.coverage)) {
		throw new Error(
			'Open interest profile must contain aggregate base-asset OI and OI-weighted perp prices'
		);
	}
	const binSize = Number(payload.bin_size);
	const valueAreaPct = Number(payload.value_area_pct);
	if (!Number.isFinite(binSize) || binSize <= 0) {
		throw new Error('Open interest profile bin_size must be positive');
	}
	if (!Number.isFinite(valueAreaPct) || valueAreaPct <= 0 || valueAreaPct > 100) {
		throw new Error('Open interest profile value_area_pct must be between 0 and 100');
	}
	if (!Array.isArray(payload.bins)) throw new Error('Open interest profile bins must be an array');

	const bins = payload.bins
		.map((bin) => ({
			price: Number(bin?.price),
			openInterestAdded: Number(bin?.open_interest_added),
			openInterestRemoved: Number(bin?.open_interest_removed),
			netOpenInterest: Number(bin?.net_open_interest),
			openInterestActivity: Number(bin?.open_interest_activity),
			inValueArea: bin?.in_value_area === true
		}))
		.filter(
			(bin) =>
				Number.isFinite(bin.price) &&
				bin.price > 0 &&
				Number.isFinite(bin.openInterestAdded) &&
				bin.openInterestAdded >= 0 &&
				Number.isFinite(bin.openInterestRemoved) &&
				bin.openInterestRemoved >= 0 &&
				Number.isFinite(bin.netOpenInterest) &&
				Number.isFinite(bin.openInterestActivity) &&
				bin.openInterestActivity > 0
		)
		.sort((left, right) => left.price - right.price);

	return {
		sessionStart: Number(payload.session_start) || 0,
		observedFrom: Number(payload.observed_from) || null,
		observedTo: Number(payload.observed_to) || null,
		binSize,
		valueAreaPct,
		totalOpenInterestActivity: Number(payload.total_open_interest_activity) || 0,
		netOpenInterestChange: Number(payload.net_open_interest_change) || 0,
		pointOfControl: Number(payload.point_of_control) || null,
		valueAreaLow: Number(payload.value_area_low) || null,
		valueAreaHigh: Number(payload.value_area_high) || null,
		source: payload.source,
		coverage: payload.coverage,
		bins
	};
}

export function isMetricAvailable(row, metric) {
	return row?.provenance?.[metric] !== 'unavailable';
}

export function fundingMetricsToBar(metrics) {
	const finite = (value) =>
		value !== null && value !== undefined && value !== '' && Number.isFinite(Number(value))
			? Number(value)
			: null;
	const mask = (value, maximum) =>
		Number.isInteger(value) && value >= 0 && value <= maximum ? value : 0;
	const fundingVenues = mask(metrics?.funding_venues, 15);
	return {
		fundingRate: fundingVenues ? finite(metrics?.funding_rate) : null,
		fundingVenues
	};
}

export function historicalRowToBar(row) {
	const candle = validateCandle(row.candle);
	const numberOrNull = (value) => {
		if (value === null || value === undefined || value === '') return null;
		const number = Number(value);
		return Number.isFinite(number) ? number : null;
	};
	const positiveOrNull = (value) => {
		const number = numberOrNull(value);
		return number !== null && number > 0 ? number : null;
	};
	const oi = isMetricAvailable(row, 'open_interest')
		? openInterestCandle({
				openInterest: positiveOrNull(row.open_interest),
				openInterestOhlc: row.open_interest_ohlc
			})
		: null;
	return {
		...fundingMetricsToBar(row.funding),
		...tradeDeltaToBar(row.trade_delta, row.candle_open_time),
		time: row.candle_open_time,
		...candle,
		openInterest: oi?.close ?? null,
		openInterestOhlc: oi
	};
}

function finiteNumber(value) {
	if (value === null || value === undefined || value === '') return null;
	const number = Number(value);
	return Number.isFinite(number) ? number : null;
}

export function validateCandle(candle) {
	if (!candle) throw new Error('Missing candle');
	const values = {};
	for (const field of ['open', 'high', 'low', 'close']) {
		values[field] = finiteNumber(candle[field]);
		if (values[field] === null || values[field] <= 0) throw new Error(`Invalid candle ${field}`);
	}
	if (
		values.high < Math.max(values.open, values.close, values.low) ||
		values.low > Math.min(values.open, values.close)
	)
		throw new Error('Invalid candle range');
	values.volume = finiteNumber(candle.volume) ?? 0;
	if (values.volume < 0) throw new Error('Invalid candle volume');
	return values;
}

/** Normalize wire events once, before anything reaches the store or renderers. */
export function liveMessageToPatch(payload) {
	if (!['candle', 'funding', 'oi', 'cvd'].includes(payload.type)) return null;
	const time = toEpochMilliseconds(payload.time);
	if (time % 60_000 !== 0) throw new Error('Market candle timestamp must be aligned to a minute');
	if (payload.type === 'candle') return { time, ...validateCandle(payload) };
	if (payload.type === 'funding') return { time, ...fundingMetricsToBar(payload) };
	if (payload.type === 'oi') {
		const oi = openInterestCandle({
			openInterest: finiteNumber(payload.value),
			openInterestOhlc: payload.ohlc
		});
		return { time, openInterest: oi?.close ?? null, openInterestOhlc: oi };
	}
	if (payload.type === 'cvd')
		return {
			time,
			...tradeDeltaToBar(payload.trade_delta, time)
		};

	return null;
}
