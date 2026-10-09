import test from 'node:test';
import assert from 'node:assert/strict';
import { TimeScale } from '../src/lib/chart/core/TimeScale.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';
import { ChartRenderer } from '../src/lib/chart/core/ChartRenderer.js';
import { ScalingEngine } from '../src/lib/chart/core/ScalingEngine.js';
import { ChartInteraction } from '../src/lib/chart/interaction/ChartInteraction.js';

const row = (i, price = i < 100 ? 100 : 1000) => ({
	time: 1_800_000_000_000 + i * 60_000,
	open: price,
	high: price + 2,
	low: price - 2,
	close: price,
	volume: 1
});
function fixture() {
	const chart = Object.create(ChartRenderer.prototype);
	chart.dataSeries = new DataSeries({ maxLength: 200 });
	chart.timeScale = new TimeScale({ width: 1000 });
	chart.priceScale = new ScalingEngine({
		width: 1000,
		height: 500,
		minPrice: 0,
		maxPrice: 1,
		startTimeMs: 0,
		endTimeMs: 1
	});
	chart.render = () => {};
	chart.independentVwapRenderer = { cacheKey: null };
	chart.sequentialVwapRenderer = { cacheKey: null };
	chart.usSessionRangeRenderer = { clear() {} };
	chart.addData(Array.from({ length: 200 }, (_, i) => row(i)));
	return chart;
}

test('new candles stay visible while following live, including retention at capacity', () => {
	const chart = fixture();
	for (let i = 200; i < 225; i++) chart.updateCandle(row(i));
	assert.equal(chart.timeScale.followingLive, true);
	assert.equal(chart.timeScale.isIndexVisible(199), true);
	assert.equal(chart.timeScale.data.at(-1).time, row(224).time);
	assert.equal(chart.timeScale.data.length, 200);
});

test('panned history preserves its timestamp anchor across prepends and trimming', () => {
	const chart = fixture();
	chart.timeScale.setLogicalRange(50.25, 90.25);
	const anchorTime = chart.timeScale.data[50].time;
	chart.addData([row(-2), row(-1), ...chart.dataSeries.bars.slice(0, 190)]);
	assert.equal(chart.timeScale.followingLive, false);
	assert.equal(
		chart.timeScale.data[Math.floor(chart.timeScale.logicalRange.from)].time,
		anchorTime
	);
	assert.equal(chart.timeScale.logicalRange.from % 1, 0.25);
	chart.updateCandle(row(201));
	assert.equal(
		chart.timeScale.data[Math.floor(chart.timeScale.logicalRange.from)].time,
		anchorTime
	);
	chart.resetView();
	assert.equal(chart.timeScale.followingLive, true);
	assert.equal(chart.timeScale.isIndexVisible(chart.dataSeries.length - 1), true);
});

test('pan and zoom recompute the price scale without waiting for a market event', () => {
	const chart = fixture();
	chart.timeScale.setLogicalRange(120, 150);
	chart.viewportChanged();
	assert.equal(chart.priceScale.minPrice, 998);
	chart.panBy(chart.timeScale.getBarTotalWidth() * 100);
	assert.equal(chart.priceScale.minPrice, 98);
	assert.equal(chart.priceScale.maxPrice, 102);
	chart.zoomAt(1.05, 300);
	assert.equal(chart.priceScale.minPrice, 98);
});

test('wheel and reset interaction delegate to the viewport API', () => {
	const chart = fixture();
	chart.timeScale.setLogicalRange(20, 50);
	const overlay = { chartRenderer: chart, canvas: { getBoundingClientRect: () => ({ left: 0 }) } };
	ChartInteraction.prototype.onWheel.call(overlay, {
		preventDefault() {},
		deltaY: -1,
		clientX: 200
	});
	assert.equal(chart.priceScale.minPrice, 98);
	ChartInteraction.prototype.onDoubleClick.call(overlay, { shiftKey: false });
	assert.equal(chart.timeScale.followingLive, true);
	assert.equal(chart.priceScale.maxPrice, 1002);
});

test('authoritative candle corrections can shrink the stored high and raise its low', () => {
	const chart = fixture();
	chart.updateCandle({ ...row(199), high: 1010, low: 990 });
	chart.updateCandle(row(199));
	assert.equal(chart.dataSeries.getLastBar().high, 1002);
	assert.equal(chart.dataSeries.getLastBar().low, 998);
});

test('live following advances the range as a growing series receives new candles', () => {
	const chart = fixture();
	chart.clearData();
	chart.addData(Array.from({ length: 20 }, (_, i) => row(i)));
	const oldTo = chart.timeScale.logicalRange.to;
	for (let i = 20; i < 40; i++) chart.updateCandle(row(i));
	assert.equal(chart.timeScale.logicalRange.to, oldTo + 20);
	assert.equal(chart.timeScale.isIndexVisible(39), true);
});

test('enabled outer bands fit with padding and follow the visible window and live changes', () => {
	const chart = fixture();
	chart.priceScale.priceMargin = 0.1;
	chart.addData(
		Array.from({ length: 200 }, (_, i) => ({
			...row(i),
			vwap: i < 100 ? 100 : 1000,
			upperBand: i < 100 ? 120 : 1200,
			lowerBand: i < 100 ? 80 : 800
		}))
	);
	chart.timeScale.setLogicalRange(120, 150);
	chart.setBandsEnabled(true);
	assert.equal(chart.priceScale.minPrice, 800);
	assert.equal(chart.priceScale.maxPrice, 1200);
	assert.ok(chart.priceScale.priceToY(1200) > 0);
	assert.ok(chart.priceScale.priceToY(800) < chart.priceScale.height);
	chart.panBy(chart.timeScale.getBarTotalWidth() * 100);
	assert.equal(chart.priceScale.minPrice, 80);
	assert.equal(chart.priceScale.maxPrice, 120);
	chart.setBandsEnabled(false);
	assert.equal(chart.priceScale.minPrice, 98);
	assert.equal(chart.priceScale.maxPrice, 102);
	chart.setBandsEnabled(true);
	chart.resetView();
	chart.updateCandle({ ...row(199), vwap: 1000, upperBand: 1500, lowerBand: 700 });
	assert.equal(chart.priceScale.minPrice, 700);
	assert.equal(chart.priceScale.maxPrice, 1500);
});

test('unavailable and invalid deviation bands cannot distort the price scale', () => {
	const chart = fixture();
	const invalid = [null, undefined, NaN, Infinity, 0, -1];
	chart.addData(
		invalid
			.map((value, i) => ({
				...row(i),
				vwap: 100,
				upperBand: value,
				lowerBand: value
			}))
			.concat([{ ...row(6), vwap: null, upperBand: 10000, lowerBand: 1 }])
	);
	chart.timeScale.setLogicalRange(0, 7);
	chart.setBandsEnabled(true);
	assert.equal(chart.priceScale.minPrice, 98);
	assert.equal(chart.priceScale.maxPrice, 102);
});

test('rolling and calendar toggles independently include their outer bands in the price scale', () => {
	const chart = fixture();
	chart.addData(
		Array.from({ length: 200 }, (_, i) => ({
			...row(i),
			vwap: 1000,
			upperBand: 1200,
			lowerBand: 800,
			rollingBands: { vwap: 1000, upperBand: 1500, lowerBand: 600 }
		}))
	);
	chart.timeScale.setLogicalRange(120, 150);
	chart.setRollingBandsEnabled(true);
	assert.equal(chart.priceScale.minPrice, 600);
	assert.equal(chart.priceScale.maxPrice, 1500);
	chart.setBandsEnabled(true);
	chart.setRollingBandsEnabled(false);
	assert.equal(chart.priceScale.minPrice, 800);
	assert.equal(chart.priceScale.maxPrice, 1200);
	chart.setBandsEnabled(false);
	assert.equal(chart.priceScale.minPrice, 998);
	assert.equal(chart.priceScale.maxPrice, 1002);
});
