import test from 'node:test';
import assert from 'node:assert/strict';
import {
	CombinedCvdIndicator,
	FundingIndicator,
	LiquidationsIndicator,
	combinedCvd,
	CVD_SERIES
} from '../src/lib/trading-charts/indicators/AggregateIndicators.js';
import {
	derivativeMetricsToBar,
	historicalRowToBar,
	mergeHistoricalAndLiveBars
} from '../src/lib/protocol/marketDataClient.js';
import { aggregateCandles } from '../src/lib/utils/timeframeAggregator.js';
import { DataSeries } from '../src/lib/trading-charts/DataSeries.js';
import { ChartRendererV2 } from '../src/lib/trading-charts/ChartRendererV2.js';
const candle = (time, metrics = {}) => ({
	time,
	open: 100,
	high: 101,
	low: 99,
	close: 100,
	volume: 1,
	...metrics
});

test('combined CVD sums signed series on a shared scale', () => {
	assert.equal(combinedCvd({ spotCvd: 200, perpCvd: -50 }), 150);
	assert.equal(combinedCvd({ spotCvd: null, perpCvd: 100 }), null);
	assert.equal(combinedCvd({ spotCvd: 0, perpCvd: 0 }), 0);
	const indicator = new CombinedCvdIndicator();
	indicator.setTimeScale({ getVisibleData: () => ({ data: [{ spotCvd: 200, perpCvd: 100 }] }) });
	indicator.updateRange();
	assert.equal(indicator.currentMax, 300);
	assert.equal(indicator.currentMin, -300);
	assert.equal(CVD_SERIES[0].color, '#3b82f6');
	assert.equal(CVD_SERIES[1].color, '#ef4444');
});

test('derivatives distinguish observed zero from unavailable history', () => {
	const zero = derivativeMetricsToBar({
		funding_rate: 0,
		funding_venues: 3,
		liquidations: 0,
		liquidation_venues: 7,
		liquidation_partial: false
	});
	assert.equal(zero.fundingRate, 0);
	assert.equal(zero.liquidations, 0);
	assert.equal(zero.liquidationPartial, false);
	assert.equal(derivativeMetricsToBar({ funding_rate: null, funding_venues: 3 }).fundingRate, null);
	assert.equal(
		derivativeMetricsToBar({ liquidations: -1, liquidation_venues: 7 }).liquidations,
		null
	);
	assert.equal(derivativeMetricsToBar().liquidations, null);
	const historical = historicalRowToBar({
		candle_open_time: 1,
		candle: { open: 1, high: 1, low: 1, close: 1 }
	});
	assert.equal(historical.fundingRate, null);
	assert.equal(historical.liquidations, null);
});

test('coverage accepts four funding venues and only three liquidation feeds', () => {
	const full = derivativeMetricsToBar({
		funding_rate: 0.0001,
		funding_venues: 15,
		liquidations: 100,
		liquidation_venues: 7,
		liquidation_partial: false
	});
	assert.equal(full.fundingVenues, 15);
	assert.equal(full.liquidationPartial, false);
	assert.equal(
		derivativeMetricsToBar({ funding_rate: 0.001, funding_venues: 63 }).fundingRate,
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

test('larger candles sum liquidations and use closing funding, including zero', () => {
	const rows = [
		candle(0, {
			fundingRate: 0.0001,
			fundingVenues: 3,
			liquidations: 100,
			liquidationVenues: 7,
			liquidationPartial: false
		}),
		candle(60000, {
			fundingRate: -0.0002,
			fundingVenues: 7,
			liquidations: 250,
			liquidationVenues: 7,
			liquidationPartial: false
		}),
		candle(120000, {
			fundingRate: 0,
			fundingVenues: 7,
			liquidations: 0,
			liquidationVenues: 7,
			liquidationPartial: false
		}),
		candle(300000, {
			fundingRate: 0.0003,
			fundingVenues: 7,
			liquidations: 50,
			liquidationVenues: 7,
			liquidationPartial: false
		})
	];
	const bars = aggregateCandles(rows, '5m');
	assert.equal(bars[0].liquidations, 350);
	assert.equal(bars[1].liquidations, 50);
	assert.equal(bars[0].fundingRate, 0);
	assert.equal(bars[0].fundingVenues, 7);
	assert.equal(bars[0].liquidationPartial, false);
	assert.equal(aggregateCandles(rows, '1m'), rows);
	rows[1].liquidations = 300;
	assert.equal(aggregateCandles(rows, '5m')[0].liquidations, 400);
});

test('missing minutes and stale funding preserve incomplete coverage', () => {
	const bars = aggregateCandles(
		[
			candle(0, { fundingRate: 0.01, liquidations: 10, liquidationPartial: false }),
			candle(120000, { fundingRate: null, liquidations: 20, liquidationPartial: false })
		],
		'5m'
	);
	assert.equal(bars[0].fundingRate, null);
	assert.equal(bars[0].liquidations, 30);
	assert.equal(bars[0].liquidationPartial, true);
	assert.equal(aggregateCandles([candle(0)], '5m')[0].liquidations, null);
});

test('chart storage and history merge retain explicit unavailability and absolute totals', () => {
	const data = new DataSeries();
	data.addBar(
		candle(0, { fundingRate: 0.01, fundingVenues: 3, liquidations: 100, liquidationPartial: false })
	);
	data.addBar(
		candle(0, { fundingRate: null, fundingVenues: 0, liquidations: 200, liquidationPartial: true })
	);
	assert.equal(data.bars[0].fundingRate, null);
	assert.equal(data.bars[0].liquidations, 200);
	assert.equal(data.bars[0].liquidationPartial, true);
	const merged = mergeHistoricalAndLiveBars(
		[candle(0, { fundingRate: 0.01, liquidations: 100 })],
		data.bars,
		new Map()
	);
	assert.equal(merged[0].fundingRate, null);
	assert.equal(merged[0].liquidations, 200);
});

test('indicator labels and axes use funding percent and liquidation dollars', () => {
	const funding = new FundingIndicator();
	assert.equal(funding.formatDisplayValue(0.0001), '+0.0100%');
	funding.updateRange([-0.0002, 0.0001]);
	assert.ok(funding.currentMax < 0.001);
	const liquidations = new LiquidationsIndicator();
	liquidations.updateRange([0, 1000]);
	assert.equal(liquidations.currentMin, 0);
	assert.ok(liquidations.currentMax > 1000);
	assert.equal(liquidations.formatDisplayValue(1000), '$1K');
});

test('six panes cover the canvas without overlaps', () => {
	const chart = { height: 701 };
	ChartRendererV2.prototype.updatePanelHeights.call(chart);
	assert.deepEqual(Object.keys(chart.panels), [
		'price',
		'openInterest',
		'cvd',
		'premium',
		'funding',
		'liquidations'
	]);
	let bottom = 0;
	for (const panel of Object.values(chart.panels)) {
		assert.equal(panel.y, bottom);
		bottom += panel.height;
	}
	assert.equal(bottom, 701);
});
