import test from 'node:test';
import assert from 'node:assert/strict';
import {
	MarketDataClient,
	createMetricState,
	getMetricFreshness,
	historicalRowToBar,
	parseMarketMessage,
	reduceMetricState
} from '../src/lib/protocol/marketDataClient.js';

test('parses schema v2 and rejects malformed or older messages', () => {
	assert.equal(parseMarketMessage('{"schema_version":2,"type":"protocol"}').type, 'protocol');
	assert.throws(() => parseMarketMessage('{'), /Invalid WebSocket JSON/);
	assert.throws(() => parseMarketMessage('{"schema_version":1,"type":"candle"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{"schema_version":2}'), /type discriminator/);
});

test('freshness treats active feeds and sparse liquidation events differently', () => {
	const state = createMetricState();
	state.lastEventTime.spotPressure = 10_000;
	state.lastEventTime.bookBalance = 20_000;
	assert.deepEqual(getMetricFreshness(state, 30_001, true), {
		spotPressure: 'stale',
		liquidationDelta: 'awaiting-event',
		bookBalance: 'live'
	});
	assert.equal(getMetricFreshness(state, 30_001, false).bookBalance, 'disconnected');
});

test('reduces historical and live decision metrics deterministically', () => {
	const historical = reduceMetricState(createMetricState(), {
		type: 'historical',
		data: [
			{
				current_time: 1000,
				spot_pressure: { value: -20 },
				liquidations: { cumulative_delta: 30 },
				book_balance: { balance_pct: 10, total_bid_value: 60, total_ask_value: 40 }
			}
		]
	});
	assert.equal(historical.values.spotPressure, -20);
	assert.equal(historical.scales.liquidationDelta, 30);

	const live = reduceMetricState(historical, {
		type: 'book_balance',
		time: 2000,
		balance_pct: -25,
		total_bid_value: 30,
		total_ask_value: 70
	});
	assert.equal(live.values.bookBalance, -25);
	assert.equal(live.lastEventTime.bookBalance, 2000);
});

test('price-only candle history does not invent trade-flow metrics', () => {
	const row = {
		price_only: true,
		candle_open_time: 1000,
		candle: { open: 100, high: 102, low: 99, close: 101, volume: 500 },
		bands: { vwap: 100.5 },
		tape: { number_of_trades: 9000 },
		imbalance: { open_interest: 1, perp_imbalance: 999, relative_perp_imbalance: 1 },
		premium: { premium: 1.5 }
	};
	const bar = historicalRowToBar(row);
	assert.equal(bar.close, 101);
	assert.equal(bar.vwap, 100.5);
	assert.equal(bar.tapeSpeed, null);
	assert.equal(bar.openInterest, null);
	assert.equal(bar.perpImbalance, null);
	assert.equal(bar.premium, null);

	const state = reduceMetricState(createMetricState(), { type: 'historical', data: [row] });
	assert.deepEqual(state, createMetricState());
});

test('historical rows honor per-metric provenance', () => {
	const row = {
		price_only: false,
		provenance: {
			tape_speed: 'futures_kline',
			perp_imbalance: 'paired_klines',
			premium: 'paired_klines',
			open_interest: 'unavailable'
		},
		candle_open_time: 1000,
		candle: { open: 100, high: 102, low: 99, close: 101, volume: 500 },
		bands: { vwap: 100.5 },
		tape: { number_of_trades: 700 },
		imbalance: { open_interest: 999, perp_imbalance: -25, relative_perp_imbalance: -0.5 },
		premium: { premium: 1.001 }
	};
	const bar = historicalRowToBar(row);
	assert.equal(bar.tapeSpeed, 700);
	assert.equal(bar.perpImbalance, -25);
	assert.equal(bar.premium, 1.001);
	assert.equal(bar.openInterest, null);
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
	FakeWebSocket.instance.onmessage({ data: '{"schema_version":2,"type":"protocol"}' });
	assert.equal(messages[0].type, 'protocol');
	client.disconnect();
});
