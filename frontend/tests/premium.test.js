import assert from 'node:assert/strict';
import test from 'node:test';
import { continuousPremium } from '../src/lib/indicators/premium.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { derivativeMetricsToBar } from '../src/lib/market/protocol.js';
import {
	PremiumIndicator,
	premiumPercentRange
} from '../src/lib/chart/renderers/PremiumIndicator.js';

test('premium never reuses funding history and keeps a simple pane title', () => {
	assert.equal(
		derivativeMetricsToBar({ premium_index: 0.01, premium_venues: 15 }).premiumIndex,
		null
	);
	assert.equal(
		derivativeMetricsToBar({ funding_rate: 0.01, funding_venues: 15 }).premiumIndex,
		null
	);
	const indicator = new PremiumIndicator();
	indicator.timeScale = {
		getVisibleData: () => ({ data: [{ premiumIndex: -0.01, premiumVenues: 11 }] })
	};
	assert.equal(indicator.getLabel(), 'Premium Index');
});

test('forming candles use sample-weighted means and corrections replace previous observations', () => {
	const minute = (time, value, samples) => ({
		time,
		open: 1,
		high: 1,
		low: 1,
		close: 1,
		premiumIndex: value,
		premiumSamples: samples,
		premiumVenues: 15
	});
	const rows = [minute(0, 0.01, 12), minute(60000, -0.02, 3)];
	let result = aggregateCandles(rows, '5m')[0];
	assert.ok(Math.abs(result.premiumIndex - 0.004) < 1e-12);
	assert.equal(result.premiumSamples, 15);
	rows[1] = minute(60000, -0.01, 12);
	result = aggregateCandles(rows, '5m')[0];
	assert.equal(result.premiumIndex, 0);
	assert.equal(result.premiumSamples, 24);
	rows.push(minute(120000, null, 0));
	result = aggregateCandles(rows, '5m')[0];
	assert.equal(result.premiumIndex, 0);
	assert.equal(result.premiumSamples, 24);
	assert.equal(result.premiumCoverageChanged, true);
});

test('premium continuity breaks on missing minutes and changing venue membership', () => {
	const previous = { index: 0, time: 0, interval: 60000, venues: 3 };
	const current = { ...previous, index: 1, time: 60000 };
	assert.ok(continuousPremium(previous, current));
	for (const change of [{ time: 120000 }, { venues: 5 }, { coverageChanged: true }, { index: 2 }]) {
		assert.ok(!continuousPremium(previous, { ...current, ...change }));
	}
});

test('larger premium candles average observations and flag intrabar coverage changes', () => {
	const bar = (i, venues = 15) => ({
		time: i * 60000,
		open: 1,
		high: 1,
		low: 1,
		close: 1,
		premiumIndex: i / 10000,
		premiumSamples: 12,
		premiumVenues: venues,
		premiumComponents: [null]
	});
	const rows = [bar(0), bar(1, 3), bar(2), bar(3), bar(4), bar(5)];
	const buckets = aggregateCandles(rows, '5m');
	assert.ok(Math.abs(buckets[0].premiumIndex - 0.0002) < 1e-12);
	assert.equal(buckets[0].premiumSamples, 60);
	assert.equal(buckets[0].premiumCoverageChanged, true);
	assert.equal(buckets[0].premiumVenues, 15);
	assert.deepEqual(buckets[0].premiumComponents, [null]);
	assert.equal(buckets[0].premiumIntervalMs, 300000);
	rows.splice(4, 1);
	assert.ok(Math.abs(aggregateCandles(rows, '5m')[0].premiumIndex - 0.00015) < 1e-12);
});

test('premium keeps zero visible and preserves percentage conversion', () => {
	assert.deepEqual(premiumPercentRange([5, 10]), { min: 0, max: 0.1 });
	assert.deepEqual(premiumPercentRange([-10, -5]), { min: -0.1, max: 0 });
	const indicator = new PremiumIndicator();
	indicator.updateRange([-25, 100]);
	assert.equal(indicator.getCursorReadout(5, 100).text, '+1.0000%');
	assert.equal(indicator.getCursorReadout(95, 100).text, '-0.2500%');
	assert.equal(indicator.readBasisPoints({ premiumIndex: 0.0001 }), 1);
	assert.equal(indicator.color, '#ffffff');
	const flat = premiumPercentRange([5, 5]);
	assert.deepEqual(flat, { min: 0, max: 0.05 });
	const zero = premiumPercentRange([0, 0]);
	assert.ok(zero.min < 0 && zero.max > 0);
});

test('premium draws a white line across zero and breaks at missing values', () => {
	const indicator = new PremiumIndicator();
	const data = [0.0001, -0.0001, null, 0.0002, 0.0001].map((premiumIndex) => ({ premiumIndex }));
	indicator.timeScale = { indexToX: (i) => i * 10 };
	const bars = indicator.visiblePremiumBars({ data, fromIndex: 0 });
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
			assert.fail('Premium trace must not fill bars or areas');
		},
		fill() {
			assert.fail('Premium trace must not fill bars or areas');
		}
	};
	indicator.renderPremiumLine(ctx, 0, 0, 100, 100, bars);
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
