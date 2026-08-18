import test from 'node:test';
import assert from 'node:assert/strict';
import {
	MarketDataClient,
	createMetricState,
	getMetricFreshness,
	historicalRowToBar,
	parseMarketMessage,
	reduceMetricState,
	volumeProfileMessageToState
} from '../src/lib/protocol/marketDataClient.js';

test('parses schema v7 and rejects malformed or older messages', () => {
	assert.equal(parseMarketMessage('{"schema_version":7,"type":"protocol"}').type, 'protocol');
	assert.throws(() => parseMarketMessage('{'), /Invalid WebSocket JSON/);
	assert.throws(() => parseMarketMessage('{"schema_version":1,"type":"candle"}'), /Unsupported/);
	assert.throws(() => parseMarketMessage('{"schema_version":7}'), /type discriminator/);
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
		bands: { vwap: 100.5, std: 2.25 },
		tape: { number_of_trades: 9000 },
		imbalance: { open_interest: 1, perp_imbalance: 999, relative_perp_imbalance: 1 },
		premium: { basis_bps: 15, normalized_score: 1 }
	};
	const bar = historicalRowToBar(row);
	assert.equal(bar.close, 101);
	assert.equal(bar.vwap, 100.5);
	assert.equal(bar.bandStd, 2.25);
	assert.equal(bar.tapeSpeed, null);
	assert.equal(bar.openInterest, null);
	assert.equal(bar.perpImbalance, null);
	assert.equal(bar.premium, null);
	assert.equal(bar.buyLiquidations, null);
	assert.equal(bar.sellLiquidations, null);

	const state = reduceMetricState(createMetricState(), { type: 'historical', data: [row] });
	assert.deepEqual(state, createMetricState());
});

test('historical rows honor per-metric provenance', () => {
	const row = {
		price_only: false,
		provenance: {
			tape_speed: 'futures_kline',
			perp_imbalance: 'paired_klines',
			premium: 'usd_premium_history',
			open_interest: 'unavailable',
			liquidation_delta: 'persisted_live'
		},
		candle_open_time: 1000,
		candle: { open: 100, high: 102, low: 99, close: 101, volume: 500 },
		bands: { vwap: 100.5, std: 2.25 },
		tape: { number_of_trades: 700 },
		imbalance: { open_interest: 999, perp_imbalance: -25, relative_perp_imbalance: -0.5 },
		premium: { basis_bps: -4.5, normalized_score: -0.5 },
		liquidations: { buy_liquidations: 125, sell_liquidations: 250 }
	};
	const bar = historicalRowToBar(row);
	assert.equal(bar.tapeSpeed, 700);
	assert.equal(bar.perpImbalance, -25);
	assert.equal(bar.premium, -4.5);
	assert.equal(bar.premiumScore, -0.5);
	assert.equal(bar.openInterest, null);
	assert.equal(bar.buyLiquidations, 125);
	assert.equal(bar.sellLiquidations, 250);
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
	FakeWebSocket.instance.onmessage({ data: '{"schema_version":7,"type":"protocol"}' });
	assert.equal(messages[0].type, 'protocol');
	client.disconnect();
});

test('accepts only locally observed BTCUSDT perpetual volume profiles', () => {
	const state = volumeProfileMessageToState({
		type: 'volume_profile',
		source: 'binance_btcusdt_perpetual_trades',
		coverage: 'locally_observed',
		session_start: 1000,
		observed_from: 1100,
		observed_to: 1200,
		bin_size: 50,
		value_area_pct: 70,
		total_quote_volume: 250000,
		point_of_control: 100025,
		value_area_low: 99900,
		value_area_high: 100200,
		bins: [
			{ price: 100075, quote_volume: 50000, in_value_area: false },
			{ price: 100025, quote_volume: 200000, in_value_area: true },
			{ price: 0, quote_volume: 1, in_value_area: true }
		]
	});

	assert.equal(state.binSize, 50);
	assert.equal(state.bins.length, 2);
	assert.equal(state.bins[0].price, 100025);
	assert.equal(state.bins[0].quoteVolume, 200000);
	assert.equal(
		volumeProfileMessageToState({
			type: 'volume_profile',
			source: 'binance_btcusdt_perpetual_trades',
			coverage: 'exchange_backfilled_and_live',
			bin_size: 50,
			value_area_pct: 70,
			bins: []
		}).coverage,
		'exchange_backfilled_and_live'
	);
	assert.throws(
		() =>
			volumeProfileMessageToState({
				type: 'volume_profile',
				source: 'binance_spot_trades',
				coverage: 'locally_observed',
				bin_size: 50,
				value_area_pct: 70,
				bins: []
			}),
		/perpetual trades/
	);
});
