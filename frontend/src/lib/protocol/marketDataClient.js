import { tradeDeltaToBar, TRADE_DELTA_FIELDS } from '../utils/rollingCvd.js';
import { openInterestCandle } from '../utils/openInterest.js';
export const SUPPORTED_SCHEMA_VERSION = 14;

export function parseMarketMessage(raw) {
	let payload;
	try {
		payload = typeof raw === 'string' ? JSON.parse(raw) : JSON.parse(String(raw));
	} catch (error) {
		throw new Error(`Invalid WebSocket JSON: ${error.message}`);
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

const PROFILE_SOURCE = 'aggregate_btc_open_interest_and_oi_weighted_perp_price';

export function openInterestProfileMessageToState(payload) {
	if (payload?.type !== 'open_interest_profile') return null;
	const acceptedCoverage = new Set(['locally_observed', 'exchange_backfilled_and_live']);
	if (payload.source !== PROFILE_SOURCE || !acceptedCoverage.has(payload.coverage)) {
		throw new Error(
			'Open interest profile must contain aggregate BTC OI and OI-weighted perp prices'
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

export const DERIVATIVE_FIELDS = [
	'fundingRate',
	'fundingVenues',
	'liquidations',
	'longLiquidations',
	'shortLiquidations',
	'liquidationVenues',
	'liquidationPartial'
];

export function derivativeMetricsToBar(metrics) {
	const finite = (value) =>
		value !== null && value !== undefined && value !== '' && Number.isFinite(Number(value))
			? Number(value)
			: null;
	const mask = (value, maximum) =>
		Number.isInteger(value) && value >= 0 && value <= maximum ? value : 0;
	const fundingVenues = mask(metrics?.funding_venues, 15);
	const liquidationVenues = mask(metrics?.liquidation_venues, 7);
	const liquidations = finite(metrics?.liquidations);
	const sideTotal = (value) => {
		const amount = finite(value);
		return liquidationVenues && amount !== null && amount >= 0 ? amount : null;
	};
	return {
		fundingRate: fundingVenues ? finite(metrics?.funding_rate) : null,
		fundingVenues,
		liquidations:
			liquidationVenues && liquidations !== null && liquidations >= 0 ? liquidations : null,
		longLiquidations: sideTotal(metrics?.long_liquidations),
		shortLiquidations: sideTotal(metrics?.short_liquidations),
		liquidationVenues,
		liquidationPartial: metrics?.liquidation_partial !== false || liquidationVenues !== 7
	};
}

export function historicalRowToBar(row) {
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
		...derivativeMetricsToBar(row.derivatives),
		...tradeDeltaToBar(row.trade_delta, row.candle_open_time),
		time: row.candle_open_time,
		open: Number(row.candle.open),
		high: Number(row.candle.high),
		low: Number(row.candle.low),
		close: Number(row.candle.close),
		volume: Number(row.candle.volume) || 0,
		openInterest: oi?.close ?? null,
		openInterestOhlc: oi,
		perpCvd: isMetricAvailable(row, 'perp_cvd')
			? numberOrNull(row.cumulative_perp_volume_delta)
			: null,
		spotCvd: isMetricAvailable(row, 'spot_cvd')
			? numberOrNull(row.cumulative_spot_volume_delta)
			: null,
		vwap: isMetricAvailable(row, 'bands') ? positiveOrNull(row.bands?.vwap) : null,
		bandStd: isMetricAvailable(row, 'bands') ? numberOrNull(row.bands?.std) : null,
		upperBand: isMetricAvailable(row, 'bands') ? positiveOrNull(row.bands?.outer_upper) : null,
		lowerBand: isMetricAvailable(row, 'bands') ? positiveOrNull(row.bands?.outer_lower) : null,
		innerUpperBand: isMetricAvailable(row, 'bands') ? positiveOrNull(row.bands?.inner_upper) : null,
		innerLowerBand: isMetricAvailable(row, 'bands') ? positiveOrNull(row.bands?.inner_lower) : null
	};
}

const HISTORICAL_INDICATOR_FIELDS = [
	...TRADE_DELTA_FIELDS,
	'openInterest',
	'openInterestOhlc',
	'perpCvd',
	'spotCvd',
	'vwap',
	'bandStd',
	'upperBand',
	'lowerBand',
	'innerUpperBand',
	'innerLowerBand'
];

/**
 * Merge a late history snapshot with bars and indicator updates already received live.
 * Live OHLC wins, while a missing live indicator falls back to its persisted value.
 * Pending updates are consumed only once their candle exists.
 */
export function mergeHistoricalAndLiveBars(historicalBars, liveBars, pendingIndicators) {
	const barsByTime = new Map(historicalBars.map((bar) => [bar.time, { ...bar }]));
	for (const liveBar of liveBars) {
		const historicalBar = barsByTime.get(liveBar.time);
		if (!historicalBar) {
			barsByTime.set(liveBar.time, { ...liveBar });
			continue;
		}

		const merged = { ...historicalBar, ...liveBar };
		for (const field of HISTORICAL_INDICATOR_FIELDS) {
			if (liveBar[field] === null || liveBar[field] === undefined) {
				merged[field] = historicalBar[field] ?? null;
			}
		}
		for (const field of DERIVATIVE_FIELDS) {
			if (liveBar[field] === undefined) merged[field] = historicalBar[field] ?? null;
		}
		barsByTime.set(liveBar.time, merged);
	}

	for (const [time, indicators] of pendingIndicators) {
		const bar = barsByTime.get(time);
		if (!bar) continue;
		Object.assign(bar, indicators);
		pendingIndicators.delete(time);
	}

	return Array.from(barsByTime.values()).sort((left, right) => left.time - right.time);
}

export class MarketDataClient {
	constructor({
		url,
		onMessage = () => {},
		onStatus = () => {},
		onError = () => {},
		shouldReconnect = () => true,
		reconnectDelayMs = 2000,
		WebSocketImpl = globalThis.WebSocket
	}) {
		Object.assign(this, {
			url,
			onMessage,
			onStatus,
			onError,
			shouldReconnect,
			reconnectDelayMs,
			WebSocketImpl
		});
		this.socket = null;
		this.reconnectTimer = null;
		this.closedByClient = false;
		this.reconnectAttempts = 0;
	}

	connect() {
		this.disconnect(false);
		this.closedByClient = false;
		this.onStatus('connecting', this.reconnectAttempts);
		try {
			this.socket = new this.WebSocketImpl(this.url);
		} catch (error) {
			this.onError(error);
			this.onStatus('error', this.reconnectAttempts);
			this.scheduleReconnect();
			return;
		}
		this.socket.onopen = () => {
			this.reconnectAttempts = 0;
			this.onStatus('connected', 0);
		};
		this.socket.onmessage = (event) => {
			try {
				this.onMessage(parseMarketMessage(event.data));
			} catch (error) {
				this.onError(error);
				this.onStatus('error', this.reconnectAttempts);
			}
		};
		this.socket.onerror = (error) => {
			this.onError(error);
			this.onStatus('error', this.reconnectAttempts);
		};
		this.socket.onclose = () => {
			this.socket = null;
			this.onStatus('disconnected', this.reconnectAttempts);
			this.scheduleReconnect();
		};
	}

	scheduleReconnect() {
		if (this.closedByClient || !this.shouldReconnect() || this.reconnectTimer) return;
		this.reconnectAttempts += 1;
		this.reconnectTimer = setTimeout(() => {
			this.reconnectTimer = null;
			this.connect();
		}, this.reconnectDelayMs);
	}

	disconnect(permanent = true) {
		this.closedByClient = permanent;
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		this.reconnectTimer = null;
		if (this.socket) {
			const socket = this.socket;
			socket.onclose = null;
			socket.close();
		}
		this.socket = null;
	}
}
