import test from 'node:test';
import assert from 'node:assert/strict';
import { OpenInterestCvdRenderer } from '../src/lib/chart/renderers/OpenInterestCvdRenderer.js';
import { PremiumIndicator } from '../src/lib/chart/renderers/PremiumIndicator.js';
import { FundingIndicator } from '../src/lib/chart/renderers/FundingIndicator.js';
import { derivativeMetricsToBar, historicalRowToBar } from '../src/lib/market/protocol.js';
import { mergeHistoricalAndLiveBars } from '../src/lib/market/history.js';
import { aggregateCandles } from '../src/lib/market/timeframes.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
const candle = (time, metrics = {}) => ({
	time,
	open: 100,
	high: 101,
	low: 99,
	close: 100,
	volume: 1,
	premiumSamples: 12,
	...metrics
});

test('open interest line scales to verified closing values rather than intrabar extrema', () => {
	const indicator = new OpenInterestCvdRenderer();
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
	assert.equal(indicator.currentMin, 109_989);
	assert.equal(indicator.currentMax, 110_011);
	assert.equal(indicator.getCursorReadout(50, 100).text, '110,000');
});

test('CVD omits background guides', () => {
	for (const indicator of [new OpenInterestCvdRenderer()]) {
		const guides = [];
		const ctx = {
			save() {},
			restore() {},
			beginPath() {},
			rect() {},
			clip() {},
			setLineDash() {},
			lineTo() {},
			stroke() {},
			moveTo(x, y) {
				guides.push(y);
			}
		};
		indicator.renderGuides(ctx, 0, 0, 100, 100);
		assert.ok(!guides.includes(50));
	}
});

test('derivatives distinguish observed zero from unavailable history', () => {
	const zero = derivativeMetricsToBar({
		premium_samples: 12,
		premium_index: 0,
		premium_venues: 3,
		liquidations: 0,
		liquidation_venues: 7,
		liquidation_partial: false
	});
	assert.equal(zero.premiumIndex, 0);
	assert.equal(zero.liquidations, 0);
	assert.equal(zero.liquidationPartial, false);
	assert.equal(
		derivativeMetricsToBar({ premium_samples: 12, premium_index: null, premium_venues: 3 })
			.premiumIndex,
		null
	);
	assert.equal(
		derivativeMetricsToBar({ liquidations: -1, liquidation_venues: 7 }).liquidations,
		null
	);
	assert.equal(derivativeMetricsToBar().liquidations, null);
	const historical = historicalRowToBar({
		candle_open_time: 1,
		candle: { open: 1, high: 1, low: 1, close: 1 }
	});
	assert.equal(historical.premiumIndex, null);
	assert.equal(historical.liquidations, null);
});

test('coverage accepts four premium venues and only three liquidation feeds', () => {
	const full = derivativeMetricsToBar({
		premium_samples: 12,
		premium_index: 0.0001,
		premium_venues: 15,
		liquidations: 100,
		liquidation_venues: 7,
		liquidation_partial: false
	});
	assert.equal(full.premiumVenues, 15);
	assert.equal(full.liquidationPartial, false);
	assert.equal(
		derivativeMetricsToBar({ premium_samples: 12, premium_index: 0.001, premium_venues: 63 })
			.premiumIndex,
		null
	);
	assert.equal(
		derivativeMetricsToBar({ liquidations: 100, liquidation_venues: 15 }).liquidations,
		null
	);
	assert.equal(
		derivativeMetricsToBar({ liquidations: 100, liquidation_venues: 3, liquidation_partial: false })
			.liquidationPartial,
		true
	);
});

test('larger candles sum liquidations and average premium, including zero', () => {
	const rows = [
		candle(0, {
			premiumIndex: 0.0001,
			premiumVenues: 3,
			liquidations: 100,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(60000, {
			premiumIndex: -0.0002,
			premiumVenues: 7,
			liquidations: 250,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(120000, {
			premiumIndex: 0,
			premiumVenues: 7,
			liquidations: 0,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(300000, {
			premiumIndex: 0.0003,
			premiumVenues: 7,
			liquidations: 50,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		})
	];
	// Include the actual closing minute of the completed five-minute bucket.
	rows.splice(3, 0, { ...rows[2], time: 180000 }, { ...rows[2], time: 240000 });
	const bars = aggregateCandles(rows, '5m');
	assert.equal(bars[0].liquidations, 350);
	assert.equal(bars[1].liquidations, 50);
	assert.ok(Math.abs(bars[0].premiumIndex - -0.00002) < 1e-12);
	assert.equal(bars[0].premiumVenues, 7);
	assert.equal(bars[0].liquidationPartial, false);
	assert.equal(aggregateCandles(rows, '1m'), rows);
	rows[1].liquidations = 300;
	assert.equal(aggregateCandles(rows, '5m')[0].liquidations, 400);
});

test('missing minutes and stale premium preserve incomplete coverage', () => {
	const bars = aggregateCandles(
		[
			candle(0, { premiumIndex: 0.01, liquidations: 10, liquidationPartial: false }),
			candle(120000, { premiumIndex: null, liquidations: 20, liquidationPartial: false })
		],
		'5m'
	);
	assert.equal(bars[0].premiumIndex, 0.01);
	assert.equal(bars[0].premiumCoverageChanged, true);
	assert.equal(bars[0].liquidations, 30);
	assert.equal(bars[0].liquidationPartial, true);
	assert.equal(aggregateCandles([candle(0)], '5m')[0].liquidations, null);
});

test('chart storage and history merge retain explicit unavailability and absolute totals', () => {
	const data = new DataSeries();
	data.addBar(
		candle(0, {
			premiumIndex: 0.01,
			premiumVenues: 3,
			liquidations: 100,
			liquidationPartial: false
		})
	);
	data.addBar(
		candle(0, { premiumIndex: null, premiumVenues: 0, liquidations: 200, liquidationPartial: true })
	);
	assert.equal(data.bars[0].premiumIndex, null);
	assert.equal(data.bars[0].liquidations, 200);
	assert.equal(data.bars[0].liquidationPartial, true);
	const merged = mergeHistoricalAndLiveBars(
		[candle(0, { premiumIndex: 0.01, liquidations: 100 })],
		data.bars,
		new Map()
	);
	assert.equal(merged[0].premiumIndex, null);
	assert.equal(merged[0].liquidations, 200);
});

test('indicator labels and axes use premium and funding percentages', () => {
	const premium = new PremiumIndicator();
	assert.equal(premium.formatDisplayValue(0.0001), '+0.0100%');
	premium.updateRange([-2, 1]);
	assert.equal(premium.minPercent, -0.02);
	assert.equal(premium.maxPercent, 0.01);
	assert.equal(premium.readBasisPoints({ premiumIndex: 0.0001 }), 1);
	assert.equal(premium.color, '#ffffff');
	const funding = new FundingIndicator();
	assert.equal(funding.formatDisplayValue(0.0001), '+0.0100%');
	assert.equal(funding.name, 'Funding Rate');
	assert.equal(funding.color, '#ffffff');
});

test('four panes cover the canvas without overlaps', () => {
	const chart = { height: 701 };
	ChartRenderer.prototype.updatePanelHeights.call(chart);
	assert.deepEqual(Object.keys(chart.panels), ['price', 'cvd', 'premium', 'funding']);
	let bottom = 0;
	for (const panel of Object.values(chart.panels)) {
		assert.equal(panel.y, bottom);
		bottom += panel.height;
	}
	assert.equal(bottom, 701);
	assert.equal(chart.panels.cvd.height, chart.panels.premium.height);
	assert.equal(chart.panels.cvd.height, chart.panels.funding.height);
});

test('long and short liquidations survive history, corrections, and timeframe aggregation separately', () => {
	const metrics = derivativeMetricsToBar({
		liquidations: 500,
		long_liquidations: 200,
		short_liquidations: 300,
		liquidation_venues: 7,
		liquidation_partial: false
	});
	const data = new DataSeries();
	data.addBar(candle(0, metrics));
	data.addBar(
		candle(60000, { ...metrics, liquidations: 100, longLiquidations: 0, shortLiquidations: 100 })
	);
	let grouped = aggregateCandles(data.bars, '5m')[0];
	assert.equal(grouped.longLiquidations, 200);
	assert.equal(grouped.shortLiquidations, 400);
	assert.equal(grouped.liquidations, 600);
	assert.equal(grouped.liquidationPartial, false);
	data.addBar(candle(0, { ...metrics, liquidations: 550, longLiquidations: 250 }));
	grouped = aggregateCandles(data.bars, '5m')[0];
	assert.equal(grouped.longLiquidations, 250);
	assert.equal(grouped.shortLiquidations, 400);
	const legacy = derivativeMetricsToBar({ liquidations: 1000, liquidation_venues: 7 });
	assert.equal(legacy.longLiquidations, null);
	assert.equal(legacy.shortLiquidations, null);
	assert.equal(
		derivativeMetricsToBar({ long_liquidations: -1, liquidation_venues: 7 }).longLiquidations,
		null
	);
	const mixed = aggregateCandles([candle(0, legacy), candle(60000, metrics)], '5m')[0];
	assert.equal(mixed.longLiquidations, 200);
	assert.equal(mixed.shortLiquidations, 300);
	assert.equal(mixed.liquidationPartial, true);
});
