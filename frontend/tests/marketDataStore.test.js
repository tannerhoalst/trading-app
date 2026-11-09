import {
	encodeChartBar,
	decodeChartBar,
	CHART_BAR_ENCODING
} from '../../packages/market-features/wire.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';

const time = Date.UTC(2026, 9, 1);
const bar = (price = 100, minute = 0) => ({
	time: time + minute * 60000,
	open: price,
	high: price,
	low: price,
	close: price,
	volume: 1,
	rollingBands: { vwap: 712 },
	rollingCvd: { score: -27 },
	sequentialVwap: { red: 190, teal: null }
});
const snapshot = (store, patch = {}) => {
	const message = {
		type: 'feature_snapshot',
		subscription_id: store.subscriptionId,
		timeframe: store.timeframe,
		feature_schema_version: 2,
		feature_stream_schema: 2,
		publisher_epoch: 'epoch',
		bar_encoding: CHART_BAR_ENCODING,
		feature_artifact_sha256: 'artifact',
		revision: 1,
		bars: [bar()],
		sequential_vwap: { segments: [], markers: [] },
		us_session_ranges: [],
		...patch
	};
	return { ...message, bars: message.bars.map(encodeChartBar) };
};
const delta = (store, patch = {}) =>
	snapshot(store, { type: 'feature_delta', base_revision: 1, revision: 2, removed: [], ...patch });

test('display preserves supplied features without deriving them from prices or volume', () => {
	const store = new MarketDataStore();
	store.applyMessage(snapshot(store));
	assert.deepEqual(store.bars, [decodeChartBar(encodeChartBar(bar()))]);
	assert.equal(store.applyMessage({ type: 'candle', time, close: 999 }), null);
	assert.equal(store.applyMessage({ type: 'historical', data: [] }), null);
	assert.equal(store.bars[0].rollingBands.vwap, 712);
});
test('corrections replace entire computed rows and overlays atomically, even shrinking values', () => {
	const store = new MarketDataStore();
	store.applyMessage(snapshot(store));
	const change = store.applyMessage(
		delta(store, {
			bars: [bar(90)],
			sequential_vwap: { segments: [], markers: [{ index: 0, side: 'red' }] }
		})
	);
	assert.equal(change.bars[0].high, 90);
	assert.equal(change.sequentialVwap.markers.length, 1);
	assert.equal(store.applyMessage(delta(store, { bars: [bar(200)] })), null);
	assert.equal(store.bars[0].close, 90);
});
test('missing revisions fail closed; a full snapshot recovers a coalesced watch update', () => {
	const store = new MarketDataStore();
	store.applyMessage(snapshot(store));
	assert.throws(
		() => store.applyMessage(delta(store, { base_revision: 2, revision: 3 })),
		/revision gap/
	);
	assert.equal(store.revision, 1);
	store.applyMessage(snapshot(store, { revision: 4, bars: [bar(300)] }));
	assert.equal(store.bars[0].close, 300);
});
test('rapid A/B/A changes reject queued outputs from earlier subscriptions', () => {
	const store = new MarketDataStore();
	const old = snapshot(store);
	store.setTimeframe('1m');
	store.setTimeframe('5m');
	assert.equal(store.applyMessage(old), null);
	store.applyMessage(snapshot(store));
	assert.equal(store.bars.length, 1);
});
test('reconnect accepts a fresh epoch and prevents cross-epoch deltas', () => {
	const store = new MarketDataStore();
	store.applyMessage(snapshot(store, { revision: 100 }));
	const old = snapshot(store, { revision: 101 });
	store.beginConnection();
	assert.equal(store.applyMessage(old), null);
	assert.throws(() => store.applyMessage(delta(store)), /revision gap/);
	store.applyMessage(snapshot(store, { publisher_epoch: 'restarted', bars: [bar(200)] }));
	assert.equal(store.bars[0].close, 200);
	assert.throws(() => store.applyMessage(delta(store, { revision: 2 })), /revision gap/);
});
test('malformed bars, schema changes, and invalid overlay indices cannot partially mutate state', () => {
	const store = new MarketDataStore();
	store.applyMessage(snapshot(store));
	for (const patch of [
		{ bars: [bar(200), { ...bar(300, 5), high: 0 }] },
		{ bars: [bar(), bar()] },
		{ sequential_vwap: { segments: [], markers: [{ index: 99 }] } },
		{ feature_stream_schema: 99 },
		{ bars: [{ ...bar(), rollingCvd: undefined, sequentialVwap: undefined, time: time + 1 }] }
	]) {
		assert.throws(() => store.applyMessage(delta(store, patch)));
		assert.equal(store.bars[0].close, 100);
		assert.equal(store.revision, 1);
	}
});
test('retention removals and upserts preserve sorted bars and explicit missing features', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyMessage(snapshot(store, { bars: [bar(), bar(101, 1)] }));
	store.applyMessage(
		delta(store, { removed: [time], bars: [{ ...bar(102, 2), rollingCvd: null }] })
	);
	assert.deepEqual(
		store.bars.map((b) => b.close),
		[101, 102]
	);
	assert.equal(store.bars[1].rollingCvd, null);
});
test('renderer never computes a missing CVD value as a fallback', () => {
	const renderer = new OpenInterestCvdRenderer();
	renderer.setDataSeries({
		bars: [
			{ ...bar(), rollingCvd: null },
			{ ...bar(101, 1), rollingCvd: { score: 7 } }
		],
		revision: 1
	});
	renderer.updateScores();
	assert.deepEqual(renderer.results, [null, { score: 7 }]);
});

test('ordinary patches preserve untouched row identity and return only changed bars', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyMessage(snapshot(store, { bars: [bar(), bar(110, 1)] }));
	const untouched = store.rows.get(time),
		map = store.rows;
	const change = store.applyMessage(delta(store, { bars: [bar(111, 1)] }));
	assert.equal(change.kind, 'patch');
	assert.equal(change.bars.length, 1);
	assert.equal(store.rows, map);
	assert.equal(store.rows.get(time), untouched);
});
