import test from 'node:test';
import assert from 'node:assert/strict';
import { CalendarBands, normalizeBandMoment } from '../src/lib/indicators/calendarBands.js';
import { bandPeriodStart, bandSession } from '../src/lib/indicators/bandSession.js';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { detectIndependentAnchors } from '../src/lib/indicators/independentAnchoredVwap.js';

const minute = 60_000;
const start = Date.UTC(2026, 9, 1);
const moment = (price, weight = 1, variance = 0, multiplier = 2.5) => ({
	weight,
	weighted_price: price * weight,
	weighted_squared: (price * price + variance) * weight,
	multiplier
});
const row = (time, price, weight = 1) => ({
	candle_open_time: time,
	candle: { open: price, high: price, low: price, close: price, volume: 1 },
	band_moment: moment(price, weight),
	bands: {
		vwap: 777,
		std: 2,
		inner_upper: 780,
		outer_upper: 783,
		inner_lower: 774,
		outer_lower: 771
	}
});
const history = (rows) => ({ type: 'historical', data: rows });
const bandUpdate = (time, price) => ({ type: 'bands', time, band_moment: moment(price) });

test('calendar mapping uses UTC boundaries, retaining the configured Monday opening on 5m', () => {
	const time = Date.UTC(2026, 10, 12, 20);
	for (const [tf, expected] of [
		['1m', Date.UTC(2026, 10, 12)],
		['5m', Date.UTC(2026, 10, 9, 13, 30)],
		['15m', Date.UTC(2026, 10, 1)],
		['30m', Date.UTC(2026, 10, 1)],
		['1h', Date.UTC(2026, 9, 1)],
		['4h', Date.UTC(2026, 0, 1)],
		['1d', Date.UTC(2026, 0, 1)]
	])
		assert.equal(bandPeriodStart(time, tf), expected);
	const monday = Date.UTC(2026, 10, 9, 13, 30);
	assert.equal(bandPeriodStart(monday - 1, '5m'), monday - 7 * 24 * 60 * minute);
	assert.equal(bandPeriodStart(monday, '5m'), monday);
	assert.equal(bandPeriodStart(time, '5m', Date.UTC(2026, 10, 9, 14)), Date.UTC(2026, 10, 9, 14));
	assert.equal(bandPeriodStart(Date.UTC(2028, 1, 29, 23, 59), '15m'), Date.UTC(2028, 1, 1));
	assert.equal(bandPeriodStart(Date.UTC(2028, 2, 1), '15m'), Date.UTC(2028, 2, 1));
	assert.throws(() => bandPeriodStart(time, 'bad'), /Unsupported/);
});

const bar = (time, price, volume = 1, extra = {}) => ({
	time,
	open: price,
	high: price,
	low: price,
	close: price,
	volume,
	...extra
});
const candleUpdate = (time, price, volume = 1) => ({ type: 'candle', ...bar(time, price, volume) });

test('HLC3 VWAP and volume-weighted deviation match hand calculations', () => {
	const calc = new CalendarBands('1m');
	const first = calc.update(bar(start, 100, 1, { high: 110, low: 90 }));
	assert.equal(first.vwap, 100);
	assert.equal(first.bandStd, 0);
	const second = calc.update(bar(start + minute, 140, 3, { high: 150, low: 100 }));
	// Typical prices are 100 and 130; volume weights are 1 and 3.
	assert.equal(second.vwap, 122.5);
	assert.ok(Math.abs(second.bandStd - Math.sqrt(168.75)) < 1e-10);
	assert.equal(second.upperBand, 122.5 + 2.5 * second.bandStd);
	assert.equal(second.innerLowerBand, 122.5 - 1.25 * second.bandStd);
	assert.equal(second.bandPartial, false);
});

test('repeated live updates replace the forming candle including its changed high and volume', () => {
	const calc = new CalendarBands('1m');
	calc.update(bar(start, 100));
	calc.update(bar(start + minute, 150));
	const last = calc.update(bar(start + minute, 200, 3));
	assert.equal(last.vwap, 175);
	assert.deepEqual(calc.update(bar(start + minute, 200, 3)), last);
	assert.equal(calc.update(bar(start + 2 * minute, 100)).vwap, 160);
	assert.throws(() => calc.update(bar(start, 100)), /rebuilding/);
});

test('OI, legacy bands and raw OI moments cannot change the volume-weighted result', () => {
	const calculate = (extra) => {
		const calc = new CalendarBands('1m');
		calc.update(bar(start, 100, 1, extra));
		return calc.update(bar(start + minute, 120, 3, extra));
	};
	assert.deepEqual(
		calculate({}),
		calculate({
			openInterest: 999999,
			vwap: 777,
			bandStd: 500,
			bandMoment: moment(999, 1000),
			upperBand: 9999
		})
	);
});

test('calendar resets apply on every timeframe, including weekly 5m', () => {
	for (const [tf, boundary, step] of [
		['1m', Date.UTC(2026, 9, 2), minute],
		['5m', Date.UTC(2026, 9, 5, 13, 30), 5 * minute],
		['15m', Date.UTC(2026, 10, 1), 15 * minute],
		['30m', Date.UTC(2026, 10, 1), 30 * minute],
		['1h', Date.UTC(2027, 0, 1), 60 * minute],
		['4h', Date.UTC(2027, 0, 1), 240 * minute]
	]) {
		const calc = new CalendarBands(tf);
		calc.update(bar(boundary - step, 100));
		assert.equal(calc.update(bar(boundary, 200)).vwap, 200);
		assert.equal(calc.update(bar(boundary + step, 100)).vwap, 150);
	}
	const monday = Date.UTC(2026, 9, 5, 13, 30);
	for (const tf of ['15m', '30m', '1h', '4h']) {
		const calc = new CalendarBands(tf);
		calc.update(bar(monday - 60 * minute, 100));
		assert.equal(calc.update(bar(monday, 200)).vwap, 150);
	}
});

test('zero volume has no weight, missing inputs break the line, and short history is partial', () => {
	const calc = new CalendarBands('1m');
	assert.equal(calc.update(bar(start, 100, 0)).vwap, null);
	assert.equal(calc.update(bar(start + minute, 100, 2)).vwap, 100);
	assert.equal(calc.update(bar(start + 2 * minute, 999, 0)).vwap, 100);
	const invalid = calc.update(bar(start + 3 * minute, 999, NaN));
	assert.equal(invalid.vwap, null);
	assert.equal(invalid.bandPartial, true);
	assert.equal(calc.update(bar(start + 4 * minute, 200, 2)).vwap, 150);
	const partial = new CalendarBands('4h').update(bar(start, 100));
	assert.equal(partial.bandPartial, true);
	assert.equal(partial.bandObservedFrom, start);
	assert.equal(partial.bandSessionStart, Date.UTC(2026, 0, 1));
	for (const value of [
		null,
		{},
		moment(NaN),
		moment(100, 0),
		{ ...moment(100), weighted_squared: 1 }
	]) {
		assert.equal(normalizeBandMoment(value), null);
	}
});

test('bands use each displayed candle HLC3 and summed volume on all timeframes', () => {
	const store = new MarketDataStore();
	const rows = [row(start, 100), row(start + minute, 120), row(start + 5 * minute, 150)];
	rows[1].candle.volume = 3;
	store.applyMessage(history(rows));
	// First 5m HLC3 = (120+100+120)/3, weight 4; second = 150, weight 1.
	const expected = (((120 + 100 + 120) / 3) * 4 + 150) / 5;
	assert.ok(Math.abs(store.bars[1].vwap - expected) < 1e-10);
	for (const tf of ['15m', '30m', '1h', '4h']) {
		store.setTimeframe(tf);
		assert.equal(store.bars[0].vwap, (150 + 100 + 150) / 3);
		assert.equal(store.bars[0].bandSessionStart, bandPeriodStart(start, tf));
	}
	store.setTimeframe('5m');
	assert.ok(Math.abs(store.bars[1].vwap - expected) < 1e-10);
	assert.equal(store.minutes.get(start).vwap, 777); // Legacy wire state is never used as the result.
});

test('late candle corrections rebuild dependent bands and remain idempotent through refresh', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	const rows = [row(start, 100), row(start + minute, 120), row(start + 2 * minute, 140)];
	store.applyMessage(history(rows));
	assert.equal(store.bars[2].vwap, 120);
	assert.equal(store.applyMessage(candleUpdate(start, 200)).kind, 'replace');
	assert.ok(Math.abs(store.bars[2].vwap - 460 / 3) < 1e-10);
	store.applyMessage(candleUpdate(start, 200));
	store.applyMessage(history(rows));
	assert.ok(Math.abs(store.bars[2].vwap - 460 / 3) < 1e-10);
	store.beginConnection();
	store.applyMessage(history(rows));
	assert.equal(store.bars[2].vwap, 120);
});

test('live incremental values match rebuilding and ignore old OI band updates', () => {
	const store = new MarketDataStore();
	store.setTimeframe('1m');
	store.applyMessage(history([row(start, 100)]));
	store.applyMessage(candleUpdate(start, 200));
	store.applyMessage(candleUpdate(start + minute, 120));
	assert.equal(store.bars[1].vwap, 160);
	const before = store.bars.map((b) => b.vwap);
	assert.deepEqual(
		store.rebuild().bars.map((b) => b.vwap),
		before
	);
	store.applyMessage(bandUpdate(start, 10000));
	assert.deepEqual(
		store.bars.map((b) => b.vwap),
		before
	);
	store.applyMessage(candleUpdate(start, 130));
	assert.equal(store.bars[1].vwap, 125);
});

test('configured weekly opening is shared with derived bands and survives timeframe changes', () => {
	const monday = Date.UTC(2026, 9, 5, 13, 30);
	const store = new MarketDataStore();
	store.applyMessage(history([row(monday - 5 * minute, 100), row(monday, 200)]));
	assert.equal(store.bars[1].vwap, 200);
	store.setBandSessionAnchor(monday + 5 * minute);
	assert.equal(store.bars[1].vwap, 150);
	store.setTimeframe('15m');
	store.setTimeframe('5m');
	assert.equal(store.bars[1].vwap, 150);
});

test('calendar band resets do not reset CVD-anchored VWAPs', () => {
	const monday = Date.UTC(2026, 9, 5, 13, 30);
	const bars = [100, 112, 104].map((price, i) => ({
		time: monday + (i - 2) * 60 * minute,
		bandSessionStart: start,
		open: price,
		high: price,
		low: price,
		close: price,
		volume: 1,
		perpDelta: [0, 10, 0][i],
		spotDelta: 0,
		deltaComplete: true,
		vwap: 100,
		innerUpperBand: 105,
		upperBand: 110,
		innerLowerBand: 95,
		lowerBand: 90
	}));
	assert.equal(detectIndependentAnchors(bars).redAnchor.index, 1);
	assert.equal(bandSession(bars[0]), bandSession(bars[2]));
	bars[2].bandSessionStart = Date.UTC(2026, 10, 1);
	assert.equal(detectIndependentAnchors(bars).redAnchor.index, 1);
});
