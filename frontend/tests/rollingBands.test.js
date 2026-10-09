import test from 'node:test';
import assert from 'node:assert/strict';
import {
	RollingBands,
	ROLLING_BAND_WINDOW,
	isRollingBandReady
} from '../src/lib/indicators/rollingBands.js';
import { CalendarBands } from '../src/lib/indicators/calendarBands.js';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { DataSeries } from '../src/lib/chart/core/DataSeries.js';

const minute = 60000;
const monday = Date.UTC(2026, 9, 5, 13, 30);
const bar = (index, price, volume = 1, extra = {}) => ({
	time: monday + index * minute,
	open: price,
	high: price,
	low: price,
	close: price,
	volume,
	...extra
});
const row = (bar) => ({ candle_open_time: bar.time, candle: bar });
const near = (actual, expected, epsilon = 1e-8) =>
	assert.ok(Math.abs(actual - expected) < epsilon, `${actual} != ${expected}`);

test('rolling bands use volume-weighted HLC3 with the same inner/outer multipliers', () => {
	const calc = new RollingBands();
	calc.update(bar(0, 100, 1, { high: 110, low: 90 }));
	const result = calc.update(bar(1, 140, 3, { high: 150, low: 100 }));
	assert.equal(result.vwap, 122.5);
	near(result.bandStd, Math.sqrt(168.75));
	near(result.upperBand, 122.5 + 2.5 * Math.sqrt(168.75));
	near(result.innerLowerBand, 122.5 - 1.25 * Math.sqrt(168.75));
	assert.equal(result.windowCount, 2);
	assert.equal(result.partial, true);
});
test('exactly the latest 1440 candles remain and width contracts when old volatility expires', () => {
	const calc = new RollingBands();
	calc.update(bar(0, 200));
	let result;
	for (let i = 1; i < ROLLING_BAND_WINDOW; i++) result = calc.update(bar(i, 100));
	assert.ok(result.bandStd > 0);
	assert.equal(result.partial, false);
	assert.equal(result.windowCount, 1440);
	result = calc.update(bar(1440, 100));
	assert.equal(result.vwap, 100);
	assert.equal(result.bandStd, 0);
	assert.equal(result.upperBand, result.lowerBand);
});
test('live replacements replace volume and price without advancing or double-counting the window', () => {
	const calc = new RollingBands(2);
	calc.update(bar(0, 100));
	calc.update(bar(1, 200));
	const replacement = calc.update(bar(1, 200, 3));
	assert.equal(replacement.vwap, 175);
	assert.deepEqual(calc.update(bar(1, 200, 3)), replacement);
	assert.equal(replacement.windowCount, 2);
	near(calc.update(bar(2, 300)).vwap, 225);
	assert.throws(() => calc.update(bar(1, 100)), /rebuilding/);
});
test('rolling bands continue across Monday while the calendar version resets', () => {
	const rolling = new RollingBands(),
		calendar = new CalendarBands('5m');
	rolling.update(bar(-5, 100));
	calendar.update(bar(-5, 100));
	assert.equal(rolling.update(bar(0, 200)).vwap, 150);
	assert.equal(calendar.update(bar(0, 200)).vwap, 200);
});
test('zero-volume and invalid slots cannot create weight and their partial flag expires', () => {
	const calc = new RollingBands(2);
	assert.equal(calc.update(bar(0, 100, 0)).vwap, null);
	assert.equal(calc.update(bar(1, 100)).vwap, 100);
	assert.equal(calc.update(bar(2, 1000, 0)).vwap, 100);
	assert.equal(calc.update(bar(3, 100, -1)).vwap, null);
	assert.equal(calc.update(bar(4, 200)).partial, true);
	assert.equal(calc.update(bar(5, 200)).partial, false);
	assert.equal(calc.update(bar(6, 200, 1, { bandInputPartial: true })).partial, true);
});
test('tree summaries agree with a direct two-pass calculation after many evictions', () => {
	const calc = new RollingBands(),
		inputs = [];
	for (let i = 0; i < 5000; i++) {
		const input = bar(i, 100000 + Math.sin(i / 13) * 20, 1 + (i % 17));
		inputs.push(input);
		const result = calc.update(input);
		if (i % 239 !== 0) continue;
		const window = inputs.slice(-1440);
		const weight = window.reduce((sum, value) => sum + value.volume, 0);
		const mean = window.reduce((sum, value) => sum + value.close * value.volume, 0) / weight;
		const variance =
			window.reduce((sum, value) => sum + value.volume * (value.close - mean) ** 2, 0) / weight;
		near(result.vwap, mean, 1e-7);
		near(result.bandStd, Math.sqrt(variance), 1e-7);
	}
});
test('tiny dispersion at a large price stays numerically stable', () => {
	const calc = new RollingBands(100);
	let result;
	for (let i = 0; i < 500; i++) result = calc.update(bar(i, 1e8 + (i % 2 ? 0.01 : -0.01)));
	near(result.vwap, 1e8, 1e-6);
	near(result.bandStd, 0.01, 1e-6);
});
test('timeframe aggregation precedes rolling calculations and toggling timeframe rebuilds both versions', () => {
	const store = new MarketDataStore();
	const inputs = Array.from({ length: 30 }, (_, i) => bar(i, i < 15 ? 100 : 200, i < 15 ? 1 : 3));
	store.applyHistory(inputs.map(row));
	for (const [timeframe, count] of [
		['1m', 30],
		['5m', 6],
		['15m', 2]
	]) {
		store.setTimeframe(timeframe);
		assert.equal(store.bars.at(-1).rollingBands.windowCount, count);
		assert.equal(store.bars.at(-1).rollingBands.vwap, 175);
		near(store.bars.at(-1).rollingBands.bandStd, Math.sqrt(1875));
	}
	store.setTimeframe('5m');
	assert.equal(store.bars.at(-1).rollingBands.windowCount, 6);
});
test('late corrections, live volume changes and chart storage preserve independent rolling values', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyHistory([bar(0, 100), bar(1, 200)].map(row));
	assert.equal(store.bars[1].rollingBands.vwap, 150);
	store.applyMessage({ type: 'candle', ...bar(0, 300) });
	assert.equal(store.bars[1].rollingBands.vwap, 250);
	store.applyMessage({ type: 'candle', ...bar(1, 200, 3) });
	assert.equal(store.bars[1].rollingBands.vwap, 225);
	const before = store.bars;
	store.rebuild();
	assert.deepEqual(store.bars, before);
	const series = new DataSeries();
	series.loadBars(store.bars);
	store.applyMessage({ type: 'candle', ...bar(1, 200) });
	series.addBar(store.bars[1]);
	assert.equal(series.bars[1].rollingBands.vwap, 250);
	series.addBar({ ...bar(3, 200), rollingBands: store.bars[1].rollingBands });
	series.fillGaps();
	assert.equal(series.bars[2].rollingBands, null);
});

test('readiness counts traded samples, rejects partial inputs and does not advance on live replacements', () => {
	const calc = new RollingBands();
	let result;
	for (let i = 0; i < 1440; i++) result = calc.update(bar(i, 100 + (i % 2), i === 0 ? 0 : 1));
	assert.equal(result.windowCount, 1440);
	assert.equal(result.sampleCount, 1439);
	assert.equal(isRollingBandReady(result), false);
	result = calc.update(bar(1439, 105, 2));
	assert.equal(result.sampleCount, 1439);
	assert.equal(isRollingBandReady(result), false);
	result = calc.update(bar(1440, 100));
	assert.equal(result.sampleCount, 1440);
	assert.equal(isRollingBandReady(result), true);
	result = calc.update(bar(1440, 100, 1, { bandInputPartial: true }));
	assert.equal(result.sampleCount, 1440);
	assert.equal(isRollingBandReady(result), false);
	result = calc.update(bar(1440, 100, 1, { bandInputPartial: false }));
	assert.equal(isRollingBandReady(result), true);
});
