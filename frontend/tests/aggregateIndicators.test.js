import test from 'node:test';
import assert from 'node:assert/strict';
import {
	AggregateCvdIndicator,
	FundingIndicator,
	LiquidationsIndicator,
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

test('CVD independently normalizes both visible ranges and removes the total series', () => {
	const indicator = new AggregateCvdIndicator();
	const data = [
		{ spotCvd: -200, perpCvd: 10000 },
		{ spotCvd: -100, perpCvd: 30000 },
		{ spotCvd: 0, perpCvd: 20000 }
	];
	indicator.setTimeScale({ getVisibleData: () => ({ data }) });
	indicator.updateRange();
	assert.equal(indicator.currentMax, 100);
	assert.equal(indicator.currentMin, 0);
	assert.deepEqual(
		data.map((bar) => indicator.normalizedValue(bar, 'spotCvd')),
		[0, 50, 100]
	);
	assert.deepEqual(
		data.map((bar) => indicator.normalizedValue(bar, 'perpCvd')),
		[0, 100, 50]
	);
	assert.deepEqual(
		CVD_SERIES.map(({ field }) => field),
		['spotCvd', 'perpCvd']
	);
	assert.equal(CVD_SERIES[0].color, '#3b82f6');
	assert.equal(CVD_SERIES[1].color, '#ef4444');
	assert.equal(indicator.getCursorReadout(50, 100).text, '50%');
	// Zooming rescales each line against only its newly visible values.
	data.shift();
	indicator.updateRange();
	assert.equal(indicator.normalizedValue(data[0], 'spotCvd'), 0);
	assert.equal(indicator.normalizedValue(data[1], 'perpCvd'), 0);
});

test('flat CVD centers at 50% while missing values stay unavailable', () => {
	const indicator = new AggregateCvdIndicator();
	indicator.setTimeScale({ getVisibleData: () => ({ data: [{ spotCvd: 0 }, { spotCvd: 0 }] }) });
	indicator.updateRange();
	assert.equal(indicator.normalizedValue({ spotCvd: 0 }, 'spotCvd'), 50);
	assert.equal(indicator.normalizedValue({ spotCvd: null }, 'spotCvd'), null);
	assert.equal(indicator.normalizedValue({}, 'perpCvd'), null);
});

test('CVD and liquidation guides omit their midlines', () => {
	for (const indicator of [new AggregateCvdIndicator(), new LiquidationsIndicator()]) {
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
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(60000, {
			fundingRate: -0.0002,
			fundingVenues: 7,
			liquidations: 250,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(120000, {
			fundingRate: 0,
			fundingVenues: 7,
			liquidations: 0,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
			liquidationPartial: false
		}),
		candle(300000, {
			fundingRate: 0.0003,
			fundingVenues: 7,
			liquidations: 50,
			liquidationVenues: 7,
			longLiquidations: 0,
			shortLiquidations: 0,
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
	funding.updateRange([-2, 1]);
	assert.equal(funding.minPercent, -0.02);
	assert.equal(funding.maxPercent, 0.01);
	assert.equal(funding.readBasisPoints({ fundingRate: 0.0001 }), 1);
	assert.equal(funding.colorForValue(0.01), '#22c55e');
	assert.equal(funding.colorForValue(-0.01), '#ef4444');
	const liquidations = new LiquidationsIndicator();
	liquidations.setTimeScale({
		getVisibleData: () => ({ data: [{ longLiquidations: 1000, shortLiquidations: 500 }] })
	});
	liquidations.updateRange();
	assert.equal(liquidations.currentMin, -liquidations.currentMax);
	assert.ok(liquidations.currentMax > 1000);
	assert.equal(liquidations.formatDisplayValue(1000), '$1K');
});

test('five panes cover the canvas without overlaps', () => {
	const chart = { height: 701 };
	ChartRendererV2.prototype.updatePanelHeights.call(chart);
	assert.deepEqual(Object.keys(chart.panels), [
		'price',
		'openInterest',
		'cvd',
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

test('liquidation bars share a centered baseline and show both sides at the same candle x', () => {
	const indicator = new LiquidationsIndicator();
	const visible = {
		data: [{ longLiquidations: 200, shortLiquidations: 300, liquidationPartial: false }]
	};
	indicator.setTimeScale({
		getVisibleData: () => visible,
		indexToX: () => 40,
		getBarWidth: () => 10
	});
	indicator.updateRange();
	assert.equal(indicator.valueToPaneY(0, 0, 100), 50);
	const rectangles = [];
	const ctx = {
		save() {},
		restore() {},
		beginPath() {},
		rect() {},
		clip() {},
		fillRect(x, y, width, height) {
			rectangles.push({ x, y, width, height, color: this.fillStyle });
		}
	};
	indicator.renderValues(ctx, 0, 0, 100, 100, visible);
	assert.equal(rectangles.length, 2);
	const [shorts, longs] = rectangles;
	assert.equal(shorts.color, '#22c55e');
	assert.equal(longs.color, '#ef4444');
	assert.equal(shorts.x, longs.x);
	assert.equal(shorts.y + shorts.height, 50);
	assert.equal(longs.y, 50);
	assert.ok(longs.height > 0 && shorts.height > 0);
	assert.equal(indicator.formatDisplayValue(-200), '-$200');
});
