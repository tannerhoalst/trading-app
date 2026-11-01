import test from 'node:test';
import assert from 'node:assert/strict';
import { MarketDataClient } from '../src/lib/market/MarketDataClient.js';
import {
	historicalRowToBar,
	parseMarketMessage,
	openInterestProfileMessageToState
} from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';

test('parses schema v14 and rejects malformed or older messages', () => {
	assert.equal(parseMarketMessage('{"schema_version":14,"type":"protocol"}').type, 'protocol');
	assert.throws(() => parseMarketMessage('{"schema_version":11,"type":"protocol"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{'), /Invalid WebSocket JSON/);
	assert.throws(() => parseMarketMessage('{"schema_version":9,"type":"candle"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{"schema_version":14}'), /type discriminator/);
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
		open_interest_ohlc: { open: 999, high: 999, low: 999, close: 999, coverage_complete: true },
		cumulative_perp_volume_delta: 750,
		cumulative_spot_volume_delta: 900,
		premium: { basis_bps: -4.5, perp_price: 99.955, spot_price: 100 }
	});
	assert.equal(bar.openInterest, 999);
	assert.equal(bar.perpCvd, 750);
	assert.equal(bar.spotCvd, null);
	assert.equal('premium' in bar, false);
	for (const field of ['vwap', 'bandStd', 'bandMoment', 'upperBand', 'lowerBand'])
		assert.equal(field in bar, false);
});

test('late history preserves live bars and consumes pending indicator updates', () => {
	const pending = new Map([
		[1000, { openInterest: 12 }],
		[3000, { openInterest: 99 }]
	]);
	const merged = mergeHistoricalAndLiveBars(
		[
			{
				time: 1000,
				open: 100,
				high: 101,
				low: 99,
				close: 100,
				volume: 1,
				perpCvd: 50
			}
		],
		[
			{
				time: 1000,
				open: 100,
				high: 103,
				low: 99,
				close: 102,
				volume: 2,
				perpCvd: null
			},
			{ time: 2000, open: 102, high: 104, low: 101, close: 103, volume: 3 }
		],
		pending
	);

	assert.equal(merged.length, 2);
	assert.equal(merged[0].close, 102);
	assert.equal(merged[0].perpCvd, 50);
	assert.equal(merged[0].openInterest, 12);
	assert.equal(merged[1].time, 2000);
	assert.deepEqual(Array.from(pending.keys()), [3000]);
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
	FakeWebSocket.instance.onmessage({ data: '{"schema_version":14,"type":"protocol"}' });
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
	stale({ data: JSON.stringify({ type: 'protocol', schema_version: 14, symbol: 'BTCUSDT' }) });
	assert.equal(errors.length, 0);
	FakeWebSocket.instance.onmessage({ data: JSON.stringify({ type: 'historical', data: [] }) });
	assert.equal(messages.length, 0);
	FakeWebSocket.instance.onmessage({
		data: JSON.stringify({ type: 'protocol', schema_version: 14, symbol: 'BTCUSDT' })
	});
	assert.match(errors.at(-1).message, /Expected ENAUSDT/);
	assert.equal(client.socket, null);
	client.connect();
	FakeWebSocket.instance.onmessage({
		data: JSON.stringify({ type: 'protocol', schema_version: 14, symbol: 'ENAUSDT' })
	});
	FakeWebSocket.instance.onmessage({ data: JSON.stringify({ type: 'historical', data: [] }) });
	assert.equal(messages.length, 2);
	client.disconnect();
});
