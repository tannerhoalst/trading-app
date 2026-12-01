import test from 'node:test';
import assert from 'node:assert/strict';
import { HurstIndicator } from '../src/lib/chart/renderers/HurstIndicator.js';
import { OpenInterestRenderer } from '../src/lib/chart/renderers/OpenInterestRenderer.js';
import { TapeSpeedRenderer } from '../src/lib/chart/renderers/TapeSpeedRenderer.js';
import { fundingMetricsToBar } from '../../packages/market-features/protocol.js';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
test('flat aggregate open interest stays centered while candles scale to the visible change', () => {
	const indicator = new OpenInterestRenderer();
	const data = [
		{
			openInterest: 110_000,
			openInterestOhlc: {
				open: 105_000,
				high: 120_000,
				low: 100_000,
				close: 110_000,
				coverage_complete: true
			}
		}
	];
	indicator.setTimeScale({ getVisibleData: () => ({ data }) });
	indicator.updateRange();
	assert.equal(indicator.maxAbsChange, 5_000);
	assert.equal(indicator.valueToPaneY(110_000, 0, 100), 50);
	assert.equal(indicator.getCursorReadout(50, 100).text, '110,000');
});

test('only Hurst draws its reference guide', () => {
	const guides = [];
	const ctx = {
		save() {},
		restore() {},
		beginPath() {},
		setLineDash() {},
		lineTo() {},
		stroke() {},
		moveTo(x, y) {
			guides.push(y);
		}
	};
	new OpenInterestRenderer().renderGuides(ctx, 0, 0, 100, 100);
	assert.deepEqual(guides, []);
	const hurst = new HurstIndicator();
	hurst.updateRange([0.43, 0.6]);
	hurst.renderGuides(ctx, 0, 0, 100, 100);
	assert.deepEqual(guides, [hurst.valueToPaneY(0.5, 0, 100)]);
});

test('obsolete derivative fields are ignored while funding survives', () => {
	assert.deepEqual(
		fundingMetricsToBar({
			funding_rate: 0,
			funding_venues: 15,
			premium_index: 0.1,
			liquidations: 20
		}),
		{ fundingRate: 0, fundingVenues: 15 }
	);
	assert.deepEqual(fundingMetricsToBar(), { fundingRate: null, fundingVenues: 0 });
});

test('five-minute panes cover the canvas without overlaps', () => {
	const chart = { height: 701, timeframe: '5m', hurstEnabled: true };
	ChartRenderer.prototype.updatePanelHeights.call(chart);
	assert.deepEqual(Object.keys(chart.panels), ['price', 'cvd', 'tapeSpeed', 'funding', 'hurst']);
	let bottom = 0;
	for (const panel of Object.values(chart.panels)) {
		assert.equal(panel.y, bottom);
		bottom += panel.height;
	}
	assert.equal(bottom, 701);
	assert.equal(chart.panels.cvd.height, chart.panels.tapeSpeed.height);
	assert.equal(chart.panels.cvd.height, chart.panels.funding.height);
});

test('tape speed draws a orange physical-pixel line and breaks across unavailable counts', () => {
	const indicator = new TapeSpeedRenderer();
	const visible = {
		data: [10, 20, null, 0, 30, 25, 2].map((tradeCount, i) => ({
			tradeCount,
			time: (i + Number(i >= 5)) * 60000,
			closed: i !== 6
		}))
	};
	indicator.setTimeScale({ getVisibleData: () => visible, indexToX: (i) => i * 10 });
	indicator.updateRange();
	indicator.intervalMs = 60000;
	const moves = [];
	const lines = [];
	const strokes = [];
	const ctx = {
		save() {},
		restore() {},
		beginPath() {},
		rect() {},
		clip() {},
		setLineDash() {},
		getTransform: () => ({ a: 2 }),
		moveTo(x) {
			moves.push(x);
		},
		lineTo(x) {
			lines.push(x);
		},
		stroke() {
			strokes.push({ color: this.strokeStyle, width: this.lineWidth });
		}
	};
	indicator.renderValues(ctx, 0, 0, 100, 100, visible);
	assert.deepEqual(moves, [-0.25, 29.75, 49.75, 58]);
	assert.deepEqual(lines, [0.25, 10, 30.25, 40, 50.25, 62]);
	assert.deepEqual(strokes, [{ color: '#ff9900', width: 0.5 }]);
});
