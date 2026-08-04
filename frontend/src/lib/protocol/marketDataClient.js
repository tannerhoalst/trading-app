export const SUPPORTED_SCHEMA_VERSION = 2;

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
			isMetricAvailable(row, 'premium') && row.premium.premium > 0 ? row.premium.premium : null,
		vwap: row.bands?.vwap > 0 ? row.bands.vwap : null,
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
