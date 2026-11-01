import assert from 'node:assert/strict';
import test from 'node:test';
import {
	FundingIndicator,
	fundingPercentRange
} from '../src/lib/chart/renderers/FundingIndicator.js';

test('funding keeps zero visible and preserves percentage conversion', () => {
	assert.deepEqual(fundingPercentRange([5, 10]), { min: 0, max: 0.1 });
	assert.deepEqual(fundingPercentRange([-10, -5]), { min: -0.1, max: 0 });
	const indicator = new FundingIndicator();
	indicator.updateRange([-25, 100]);
	assert.equal(indicator.getCursorReadout(5, 100).text, '+1.0000%');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-0.2500%');
	assert.equal(indicator.readBasisPoints({ fundingRate: 0.0001 }), 1);
	assert.equal(indicator.color, '#ffffff');
	const flat = fundingPercentRange([5, 5]);
	assert.deepEqual(flat, { min: 0, max: 0.05 });
	const zero = fundingPercentRange([0, 0]);
	assert.ok(zero.min < 0 && zero.max > 0);
});

test('funding draws a white line across zero and breaks at missing values', () => {
	const indicator = new FundingIndicator();
	const data = [0.0001, -0.0001, null, 0.0002, 0.0001].map((fundingRate) => ({ fundingRate }));
	indicator.timeScale = { indexToX: (i) => i * 10 };
	const bars = indicator.visibleFundingBars({ data, fromIndex: 0 });
	indicator.updateRange(bars.map((bar) => bar.basisPoints));
	const strokes = [];
	let path;
	const ctx = {
		save() {},
		restore() {},
		rect() {},
		clip() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push([x, y]);
		},
		lineTo(x, y) {
			path.push([x, y]);
		},
		stroke() {
			strokes.push({ color: this.strokeStyle, path });
		},
		fillRect() {
			assert.fail('Funding trace must not fill bars or areas');
		},
		fill() {
			assert.fail('Funding trace must not fill bars or areas');
		}
	};
	indicator.renderFundingLine(ctx, 0, 0, 100, 100, bars);
	assert.equal(strokes.length, 2);
	assert.deepEqual(
		strokes.map((stroke) => stroke.color),
		['#ffffff', '#ffffff']
	);
	assert.deepEqual(
		strokes[0].path.map(([x]) => x),
		[0, 10]
	);
	assert.deepEqual(
		strokes[1].path.map(([x]) => x),
		[30, 40]
	);
});

test('funding restores closing estimates through history, live replacement, and timeframe changes', async () => {
	const { MarketDataStore } = await import('../src/lib/market/MarketDataStore.js');
	const { derivativeMetricsToBar } = await import('../src/lib/market/protocol.js');
	const start = Date.UTC(2026, 9, 1);
	const metrics = (funding_rate) => ({
		funding_rate,
		funding_venues: 15,
		premium_index: 0.0003,
		premium_samples: 12,
		premium_venues: 15
	});
	const rows = [0.0001, -0.0002, 0, 0.0004, 0.0005].map((rate, i) => ({
		candle_open_time: start + i * 60000,
		candle: { open: 100, high: 101, low: 99, close: 100, volume: 1 },
		derivatives: metrics(rate)
	}));
	const store = new MarketDataStore();
	store.applyHistory(rows);
	assert.equal(store.bars[0].fundingRate, 0.0005);
	assert.equal(store.bars[0].fundingVenues, 15);
	assert.ok(Math.abs(store.bars[0].premiumIndex - 0.0003) < 1e-12);
	store.applyMessage({ type: 'derivatives', time: start + 4 * 60000, ...metrics(-0.0006) });
	store.applyHistory(rows);
	assert.equal(store.bars[0].fundingRate, -0.0006);
	store.setTimeframe('1m');
	assert.deepEqual(
		store.bars.map((bar) => bar.fundingRate),
		[0.0001, -0.0002, 0, 0.0004, -0.0006]
	);
	store.setTimeframe('5m');
	store.applyMessage({ type: 'derivatives', time: start + 4 * 60000, ...metrics(null) });
	assert.equal(store.bars[0].fundingRate, null);
	assert.ok(Math.abs(store.bars[0].premiumIndex - 0.0003) < 1e-12);
	assert.equal(derivativeMetricsToBar({ funding_rate: 0, funding_venues: 1 }).fundingRate, 0);
	assert.equal(derivativeMetricsToBar({ funding_rate: 0.01, funding_venues: 0 }).fundingRate, null);
	assert.equal(
		derivativeMetricsToBar({ funding_rate: 0.01, funding_venues: 63 }).fundingRate,
		null
	);
	assert.equal(derivativeMetricsToBar().fundingRate, null);
});
