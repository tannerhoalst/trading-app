export const SUPPORTED_SCHEMA_VERSION = 7;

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

const FUTURES_VOLUME_PROFILE_SOURCE = 'binance_btcusdt_perpetual_trades';

/**
 * Validate and normalize the futures-only volume-at-price snapshot.
 * Spot or synthetic profiles are intentionally rejected at the protocol boundary.
 */
export function volumeProfileMessageToState(payload) {
	if (payload?.type !== 'volume_profile') return null;
	const acceptedCoverage = new Set([
		'locally_observed',
		'exchange_backfill_in_progress',
		'exchange_backfilled_and_live'
	]);
	if (payload.source !== FUTURES_VOLUME_PROFILE_SOURCE || !acceptedCoverage.has(payload.coverage)) {
		throw new Error('Volume profile must contain locally observed BTCUSDT perpetual trades');
	}

	const binSize = Number(payload.bin_size);
	const valueAreaPct = Number(payload.value_area_pct);
	if (!Number.isFinite(binSize) || binSize <= 0) {
		throw new Error('Volume profile bin_size must be positive');
	}
	if (!Number.isFinite(valueAreaPct) || valueAreaPct <= 0 || valueAreaPct > 100) {
		throw new Error('Volume profile value_area_pct must be between 0 and 100');
	}
	if (!Array.isArray(payload.bins)) {
		throw new Error('Volume profile bins must be an array');
	}

	const bins = payload.bins
		.map((bin) => ({
			price: Number(bin?.price),
			quoteVolume: Number(bin?.quote_volume),
			inValueArea: bin?.in_value_area === true
		}))
		.filter(
			(bin) =>
				Number.isFinite(bin.price) &&
				bin.price > 0 &&
				Number.isFinite(bin.quoteVolume) &&
				bin.quoteVolume > 0
		)
		.sort((left, right) => left.price - right.price);

	return {
		sessionStart: Number(payload.session_start) || 0,
		observedFrom: Number(payload.observed_from) || null,
		observedTo: Number(payload.observed_to) || null,
		binSize,
		valueAreaPct,
		totalQuoteVolume: Number(payload.total_quote_volume) || 0,
		pointOfControl: Number(payload.point_of_control) || null,
		valueAreaLow: Number(payload.value_area_low) || null,
		valueAreaHigh: Number(payload.value_area_high) || null,
		source: payload.source,
		coverage: payload.coverage,
		bins
	};
}

export function createMetricState() {
	return {
		values: {
			spotPressure: 0,
			liquidationDelta: 0,
			bookBalance: 0,
			totalBidValue: 0,
			totalAskValue: 0
		},
		scales: { spotPressure: 1, liquidationDelta: 1 },
		lastEventTime: { spotPressure: null, liquidationDelta: null, bookBalance: null }
	};
}

export function hasTradeMetrics(row) {
	return (
		isMetricAvailable(row, 'tape_speed') ||
		isMetricAvailable(row, 'perp_imbalance') ||
		isMetricAvailable(row, 'premium') ||
		isMetricAvailable(row, 'open_interest')
	);
}

export function isMetricAvailable(row, metric) {
	const source = row?.provenance?.[metric];
	if (typeof source === 'string') return source !== 'unavailable';
	return row?.price_only !== true;
}

export function historicalRowToBar(row) {
	const premiumBasisBps = Number(row?.premium?.basis_bps);
	const premiumScore = Number(row?.premium?.normalized_score);
	const liquidationSource = row?.provenance?.liquidation_delta;
	const liquidationsAvailable =
		typeof liquidationSource === 'string' && liquidationSource !== 'unavailable';
	return {
		time: row.candle_open_time,
		open: row.candle.open,
		high: row.candle.high,
		low: row.candle.low,
		close: row.candle.close,
		volume: row.candle.volume,
		tapeSpeed: isMetricAvailable(row, 'tape_speed') ? row.tape.number_of_trades : null,
		openInterest:
			isMetricAvailable(row, 'open_interest') && row.imbalance.open_interest > 0
				? row.imbalance.open_interest
				: null,
		perpImbalance: isMetricAvailable(row, 'perp_imbalance') ? row.imbalance.perp_imbalance : null,
		relativePerpImbalance: isMetricAvailable(row, 'perp_imbalance')
			? row.imbalance.relative_perp_imbalance
			: null,
		premium:
			isMetricAvailable(row, 'premium') && Number.isFinite(premiumBasisBps)
				? premiumBasisBps
				: null,
		premiumScore:
			isMetricAvailable(row, 'premium') && Number.isFinite(premiumScore) ? premiumScore : null,
		buyLiquidations:
			liquidationsAvailable && Number.isFinite(Number(row?.liquidations?.buy_liquidations))
				? Number(row.liquidations.buy_liquidations)
				: null,
		sellLiquidations:
			liquidationsAvailable && Number.isFinite(Number(row?.liquidations?.sell_liquidations))
				? Number(row.liquidations.sell_liquidations)
				: null,
		vwap: row.bands?.vwap > 0 ? row.bands.vwap : null,
		bandStd: row.bands?.std >= 0 ? row.bands.std : null,
		upperBand: row.bands?.outer_upper > 0 ? row.bands.outer_upper : null,
		lowerBand: row.bands?.outer_lower > 0 ? row.bands.outer_lower : null,
		innerUpperBand: row.bands?.inner_upper > 0 ? row.bands.inner_upper : null,
		innerLowerBand: row.bands?.inner_lower > 0 ? row.bands.inner_lower : null,
		priceOnly: row?.price_only === true
	};
}

export function reduceMetricState(state, payload) {
	if (payload.type === 'historical' && payload.data?.length) {
		const metricRows = payload.data.filter(hasTradeMetrics);
		const latest = metricRows[metricRows.length - 1];
		if (!latest) return state;
		return {
			values: {
				spotPressure: latest.spot_pressure?.value ?? 0,
				liquidationDelta: latest.liquidations?.cumulative_delta ?? 0,
				bookBalance: latest.book_balance?.balance_pct ?? 0,
				totalBidValue: latest.book_balance?.total_bid_value ?? 0,
				totalAskValue: latest.book_balance?.total_ask_value ?? 0
			},
			scales: {
				spotPressure: Math.max(
					1,
					...metricRows.map((item) => Math.abs(item.spot_pressure?.value ?? 0))
				),
				liquidationDelta: Math.max(
					1,
					...metricRows.map((item) => Math.abs(item.liquidations?.cumulative_delta ?? 0))
				)
			},
			lastEventTime: {
				spotPressure: latest.current_time ?? null,
				liquidationDelta: latest.current_time ?? null,
				bookBalance: latest.current_time ?? null
			}
		};
	}

	if (payload.type === 'spot_pressure') {
		return {
			...state,
			values: { ...state.values, spotPressure: payload.value },
			scales: {
				...state.scales,
				spotPressure: Math.max(state.scales.spotPressure, Math.abs(payload.value))
			},
			lastEventTime: { ...state.lastEventTime, spotPressure: payload.time }
		};
	}
	if (payload.type === 'liquidation_delta') {
		return {
			...state,
			values: { ...state.values, liquidationDelta: payload.cumulative_delta },
			scales: {
				...state.scales,
				liquidationDelta: Math.max(
					state.scales.liquidationDelta,
					Math.abs(payload.cumulative_delta)
				)
			},
			lastEventTime: { ...state.lastEventTime, liquidationDelta: payload.time }
		};
	}
	if (payload.type === 'book_balance') {
		return {
			...state,
			values: {
				...state.values,
				bookBalance: payload.balance_pct,
				totalBidValue: payload.total_bid_value,
				totalAskValue: payload.total_ask_value
			},
			lastEventTime: { ...state.lastEventTime, bookBalance: payload.time }
		};
	}
	return state;
}

export function getMetricFreshness(state, nowMs, connected, activeFeedTimeoutMs = 15_000) {
	if (!connected) {
		return {
			spotPressure: 'disconnected',
			liquidationDelta: 'disconnected',
			bookBalance: 'disconnected'
		};
	}
	const activeStatus = (timestamp) =>
		timestamp !== null && nowMs - timestamp <= activeFeedTimeoutMs ? 'live' : 'stale';
	return {
		spotPressure: activeStatus(state.lastEventTime.spotPressure),
		// Liquidations are sparse by nature: silence is not evidence of a stale futures stream.
		liquidationDelta: state.lastEventTime.liquidationDelta === null ? 'awaiting-event' : 'live',
		bookBalance: activeStatus(state.lastEventTime.bookBalance)
	};
}

export class MarketDataClient {
	constructor({
		url,
		onMessage,
		onStatus = () => {},
		onError = () => {},
		shouldReconnect = () => true,
		reconnectDelayMs = 2000,
		WebSocketImpl = globalThis.WebSocket
	}) {
		this.url = url;
		this.onMessage = onMessage;
		this.onStatus = onStatus;
		this.onError = onError;
		this.shouldReconnect = shouldReconnect;
		this.reconnectDelayMs = reconnectDelayMs;
		this.WebSocketImpl = WebSocketImpl;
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
