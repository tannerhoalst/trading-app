import test from 'node:test';
import assert from 'node:assert/strict';
import { MarketDataClient } from '../src/lib/market/MarketDataClient.js';
import {
	historicalRowToBar,
	parseMarketMessage,
	openInterestProfileMessageToState
} from '../../packages/market-features/protocol.js';

test('parses schema v19 and rejects malformed or older messages', () => {
	assert.equal(parseMarketMessage('{"schema_version":19,"type":"protocol"}').type, 'protocol');
	assert.throws(() => parseMarketMessage('{"schema_version":11,"type":"protocol"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{'), /Invalid WebSocket JSON/);
	assert.throws(() => parseMarketMessage('{"schema_version":9,"type":"candle"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{"schema_version":19}'), /type discriminator/);
});

test('historical rows expose only active aggregate indicators', () => {
	const bar = historicalRowToBar({
		provenance: {
			bands: 'persisted_live',
			open_interest: 'persisted_live',
			perp_cvd: 'persisted_live',
			spot_cvd: 'unavailable',
			premium: 'persisted_live'
		},
		candle_open_time: 1000,
		candle: { open: 100, high: 102, low: 99, close: 101, volume: 500 },
		bands: { vwap: 100.5, std: 2.25, outer_upper: 105, outer_lower: 95 },
		open_interest: 999,
		open_interest_ohlc: {
			venue_mask: 47,
			open: 999,
			high: 999,
			low: 999,
			close: 999,
			coverage_complete: true
		},
		cumulative_perp_volume_delta: 750,
		cumulative_spot_volume_delta: 900,
		premium: { basis_bps: -4.5, perp_price: 99.955, spot_price: 100 }
	});
	assert.equal(bar.openInterest, 999);
	assert.equal('perpCvd' in bar, false);
	assert.equal('spotCvd' in bar, false);
	assert.equal('premium' in bar, false);
	for (const field of ['vwap', 'bandStd', 'bandMoment', 'upperBand', 'lowerBand'])
		assert.equal(field in bar, false);
});

class FakeWebSocket {
	static OPEN = 1;
	constructor(url) {
		this.url = url;
		this.readyState = FakeWebSocket.OPEN;
		FakeWebSocket.instance = this;
	}
	close() {
		this.readyState = 3;
	}
}

test('client owns inbound message parsing', () => {
	const messages = [];
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		onMessage: (message) => messages.push(message),
		WebSocketImpl: FakeWebSocket
	});
	client.connect();
	FakeWebSocket.instance.onopen();
	FakeWebSocket.instance.onmessage({ data: '{"schema_version":19,"type":"protocol"}' });
	assert.equal(messages[0].type, 'protocol');
	client.disconnect();
});

test('accepts aggregate BTC open-interest profiles', () => {
	const state = openInterestProfileMessageToState({
		type: 'open_interest_profile',
		source: 'aggregate_btc_open_interest_and_oi_weighted_perp_price',
		coverage: 'locally_observed',
		bin_size: 50,
		value_area_pct: 70,
		bins: [
			{
				price: 100025,
				open_interest_added: 175,
				open_interest_removed: 25,
				net_open_interest: 150,
				open_interest_activity: 200,
				in_value_area: true
			}
		]
	});
	assert.equal(state.bins.length, 1);
	assert.equal(state.bins[0].netOpenInterest, 150);
});

test('accepts the sampled archive profile without mislabelling it as complete history', () => {
	const state = openInterestProfileMessageToState({
		type: 'open_interest_profile',
		source: 'aggregate_btc_open_interest_and_oi_weighted_perp_price',
		coverage: 'archive_sampled_and_locally_observed',
		bin_size: 50,
		value_area_pct: 70,
		bins: []
	});
	assert.equal(state.coverage, 'archive_sampled_and_locally_observed');
});

test('replacing or disposing a socket detaches its callbacks and cancels reconnects', () => {
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FakeWebSocket
	});
	client.connect();
	const first = FakeWebSocket.instance;
	client.connect();
	for (const field of ['onopen', 'onmessage', 'onerror', 'onclose'])
		assert.equal(first[field], null);
	const second = FakeWebSocket.instance;
	second.onclose();
	assert.notEqual(client.reconnectTimer, null);
	client.disconnect();
	assert.equal(client.reconnectTimer, null);
	client.scheduleReconnect();
	assert.equal(client.reconnectTimer, null);
});

test('a market-specific connection rejects the wrong symbol and stale socket events', () => {
	const messages = [];
	const errors = [];
	const client = new MarketDataClient({
		url: 'ws://example.test/ws?symbol=ENAUSDT',
		expectedSymbol: 'ENAUSDT',
		WebSocketImpl: FakeWebSocket,
		onMessage: (m) => messages.push(m),
		onError: (e) => errors.push(e)
	});
	client.connect();
	const stale = FakeWebSocket.instance.onmessage;
	client.connect();
	stale({ data: JSON.stringify({ type: 'protocol', schema_version: 19, symbol: 'BTCUSDT' }) });
	assert.equal(errors.length, 0);
	FakeWebSocket.instance.onmessage({ data: JSON.stringify({ type: 'historical', data: [] }) });
	assert.equal(messages.length, 0);
	client.connect();
	FakeWebSocket.instance.onmessage({
		data: JSON.stringify({ type: 'protocol', schema_version: 19, symbol: 'BTCUSDT' })
	});
	assert.match(errors.at(-1).message, /Expected ENAUSDT/);
	assert.equal(client.socket, null);
	client.connect();
	FakeWebSocket.instance.onmessage({
		data: JSON.stringify({ type: 'protocol', schema_version: 19, symbol: 'ENAUSDT' })
	});
	FakeWebSocket.instance.onmessage({ data: JSON.stringify({ type: 'historical', data: [] }) });
	assert.equal(messages.length, 2);
	client.disconnect();
});

function fakeTimers() {
	const callbacks = [];
	const cleared = [];
	return {
		callbacks,
		cleared,
		setTimeoutImpl: (callback) => callbacks.push(callback) - 1,
		clearTimeoutImpl: (id) => cleared.push(id)
	};
}

test('queued events and retries cannot change a replacement connection or restart a stopped client', () => {
	const timers = fakeTimers();
	const statuses = [];
	const errors = [];
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FakeWebSocket,
		onStatus: (status) => statuses.push(status),
		onError: (error) => errors.push(error),
		...timers
	});
	client.connect();
	const first = client.socket;
	const stale = { open: first.onopen, close: first.onclose, error: first.onerror };
	stale.close();
	assert.equal(client.reconnectTimer, 0); // Timer IDs may be zero.
	client.connect();
	const replacement = client.socket;
	replacement.onopen();
	const count = statuses.length;
	stale.open();
	stale.error(new Error('old socket'));
	stale.close();
	timers.callbacks[0](); // A cleared callback may already have been queued.
	assert.equal(client.socket, replacement);
	assert.equal(statuses.length, count);
	assert.deepEqual(errors, []);
	assert.deepEqual(timers.cleared, [0]);
	assert.equal(client.reconnectTimer, null);
	const close = replacement.onclose;
	close();
	close();
	assert.equal(timers.callbacks.length, 3); // Retry, inactivity deadline, replacement retry.
	client.disconnect();
	timers.callbacks[2]();
	assert.equal(client.socket, null);
	assert.equal(client.reconnectTimer, null);
	assert.equal(statuses.length, count + 1);
});

test('constructor failures retry once and explicit stop prevents further retries', () => {
	const timers = fakeTimers();
	let attempts = 0;
	class FailsOnce extends FakeWebSocket {
		constructor(url) {
			if (++attempts === 1) throw new Error('cannot connect');
			super(url);
		}
	}
	const statuses = [];
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FailsOnce,
		onStatus: (status) => statuses.push(status),
		...timers
	});
	client.connect();
	assert.deepEqual(statuses, ['connecting', 'error']);
	client.scheduleReconnect();
	assert.equal(timers.callbacks.length, 1);
	timers.callbacks[0]();
	client.socket.onopen();
	assert.equal(client.reconnectAttempts, 0);
	assert.equal(client.reconnectTimer, null);
	assert.deepEqual(statuses, ['connecting', 'error', 'connecting', 'connected']);
	client.disconnect();
	client.scheduleReconnect();
	assert.equal(timers.callbacks.length, 2); // Retry plus the connected socket inactivity deadline.
});

test('consumer callbacks can stop or replace a connection without the old transition continuing', () => {
	const timers = fakeTimers();
	const statuses = [];
	let stopOnConnect = true;
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FakeWebSocket,
		onStatus: (status) => {
			statuses.push(status);
			if (stopOnConnect && status === 'connecting') client.disconnect();
			if (status === 'disconnected') client.connect();
		},
		onError: () => client.connect(),
		...timers
	});
	client.connect();
	assert.equal(client.socket, null);
	stopOnConnect = false;
	client.connect();
	const first = client.socket;
	first.onerror(new Error('retry now'));
	const replacement = client.socket;
	assert.notEqual(replacement, first);
	assert.equal(statuses.at(-1), 'connecting'); // No stale 'error' after replacement.
	replacement.onclose();
	assert.notEqual(client.socket, replacement);
	assert.equal(client.reconnectTimer, null);
	assert.equal(timers.callbacks.length, 0);
	client.disconnect();
});

test('silent feature stalls expire even while control messages continue, and old timers cannot close a replacement', () => {
	const timers = [],
		statuses = [];
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FakeWebSocket,
		setTimeoutImpl: (callback) => {
			timers.push(callback);
			return timers.length - 1;
		},
		clearTimeoutImpl: () => {},
		onStatus: (status) => statuses.push(status),
		inactivityTimeoutMs: 100
	});
	client.connect();
	const first = FakeWebSocket.instance;
	first.onopen();
	first.onmessage({ data: JSON.stringify({ type: 'system' }) });
	timers[0]();
	assert.equal(first.readyState, 3);
	assert.equal(statuses.at(-1), 'error');
	client.connect();
	const next = FakeWebSocket.instance;
	next.onopen();
	timers[0]();
	assert.equal(next.readyState, FakeWebSocket.OPEN);
	client.disconnect();
});

test('a queued inactivity callback cannot close a connection refreshed by a newer feature', () => {
	const timers = fakeTimers();
	const client = new MarketDataClient({
		url: 'ws://example.test/ws',
		WebSocketImpl: FakeWebSocket,
		...timers
	});
	client.connect();
	const socket = client.socket;
	socket.onopen();
	const staleDeadline = timers.callbacks[0];
	socket.onmessage({ data: JSON.stringify({ type: 'feature_delta', schema_version: 19 }) });
	staleDeadline();
	assert.equal(client.socket, socket);
	assert.equal(socket.readyState, FakeWebSocket.OPEN);
	timers.callbacks[1]();
	assert.equal(socket.readyState, 3);
	assert.equal(client.socket, null);
	client.disconnect();
});
