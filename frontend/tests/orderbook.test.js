import test from 'node:test';
import assert from 'node:assert/strict';
import { OrderBookStore } from '../src/lib/market/OrderBookStore.js';
import { OrderBookRenderer } from '../src/lib/chart/renderers/OrderBookRenderer.js';
const bar = (time) => ({
	time,
	obi: [10, null, -5, null],
	ofi: 2,
	normalized_ofi: 0.2,
	coverage: [1, 0, 1, 0],
	complete: true,
	provisional: false
});
const message = (extra = {}) => ({
	type: 'orderbook_features',
	schema: 1,
	symbol: 'BTCUSDT',
	venue: 'binance',
	market: 'perpetual',
	timeframe: '1m',
	subscription_id: 1,
	epoch: 'a',
	revision: 1,
	replace: true,
	retained_from_ms: 0,
	bars: [bar(60000)],
	eligible: true,
	...extra
});
test('book patches retain older rows; gap values remain null', () => {
	const s = new OrderBookStore();
	s.apply(message(), '1m', 1, 'BTCUSDT');
	const first = s.rows.get(60000);
	s.apply(message({ revision: 5, replace: false, bars: [bar(120000)] }), '1m', 1, 'BTCUSDT');
	assert.equal(s.rows.size, 2);
	assert.equal(s.rows.get(60000), first);
	assert.equal(first.obi[1], null);
	assert.equal(s.apply(message({ timeframe: '5m' }), '1m', 1, 'BTCUSDT'), false);
});
test('restarts need snapshots; malformed messages cannot partly update display', () => {
	const s = new OrderBookStore();
	s.apply(message(), '1m', 1, 'BTCUSDT');
	assert.throws(() => s.apply(message({ epoch: 'b', replace: false }), '1m', 1, 'BTCUSDT'));
	assert.throws(() =>
		s.apply(
			message({ bars: [bar(120000), { ...bar(180000), obi: [NaN, 0, 0, 0] }] }),
			'1m',
			1,
			'BTCUSDT'
		)
	);
	assert.equal(s.rows.size, 1);
	assert.ok(s.rows.has(60000));
	assert.throws(() => s.apply(message({ symbol: 'ENAUSDT' }), '1m', 1, 'BTCUSDT'));
});
test('renderer selects server outputs without deriving or filling missing values', () => {
	const r = new OrderBookRenderer('obi');
	r.band = 1;
	assert.equal(r.value(bar(1)), null);
	r.band = 2;
	assert.equal(r.value(bar(1)), -5);
	const f = new OrderBookRenderer('ofi');
	assert.equal(f.value(bar(1)), 0.2);
	f.normalized = false;
	assert.equal(f.value(bar(1)), 2);
	assert.equal(f.value(undefined), null);
});
