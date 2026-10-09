import test from 'node:test';
import assert from 'node:assert/strict';
import { calculateSequentialVwaps } from '../src/lib/indicators/sequentialVwap.js';
import { SequentialVwapRenderer } from '../src/lib/chart/renderers/SequentialVwap.js';
import { MarketDataStore } from '../src/lib/market/MarketDataStore.js';
import { RollingBands } from '../src/lib/indicators/rollingBands.js';

const readyBands = (extra = {}) => ({
	windowCount: 1440,
	sampleCount: 1440,
	partial: false,
	vwap: 100,
	bandStd: 10,
	...extra
});
const candle = (i, extra = {}) => ({
	time: i * 60000,
	open: 100,
	high: 110,
	low: 90,
	close: 100,
	volume: 1,
	...extra,
	rollingBands: extra.rollingBands === null ? null : readyBands(extra.rollingBands)
});
const resets = (result, side) =>
	result.markers.filter((m) => m.side === side && m.reason === 'deviation-record');
const mirror = (bars) =>
	bars.map((b) => ({
		...b,
		open: 300 - b.open,
		high: 300 - b.low,
		low: 300 - b.high,
		close: 300 - b.close,
		rollingBands: b.rollingBands ? { ...b.rollingBands, vwap: 300 - b.rollingBands.vwap } : null
	}));
const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-10, `${a} != ${b}`);

test('line sources remain volume-weighted high/mid and mid/low', () => {
	const result = calculateSequentialVwaps([
		candle(0),
		candle(1, { high: 108, low: 92, volume: 3 })
	]);
	assert.deepEqual(result.redVwap, [105, 104.25]);
	assert.deepEqual(result.tealVwap, [95, 95.75]);
	assert.equal(result.segments.length, 2);
});

test('a lower price can make a higher deviation record without crossing the sell VWAP, mirrored for buys', () => {
	const bars = [
		candle(0, { open: 120, high: 125, low: 110, close: 120 }),
		candle(1, {
			open: 114,
			high: 120,
			low: 110,
			close: 116,
			rollingBands: { vwap: 90, bandStd: 5 }
		})
	];
	for (const [input, side] of [
		[bars, 'red'],
		[mirror(bars), 'teal']
	]) {
		const result = calculateSequentialVwaps(input),
			marker = resets(result, side)[0];
		assert.equal(marker.index, 1);
		near(
			marker.anchorScore,
			(100 * (input[0].close - input[0].rollingBands.vwap)) / input[0].rollingBands.vwap
		);
		near(
			marker.deviationScore,
			(100 * (input[1].close - input[1].rollingBands.vwap)) / input[1].rollingBands.vwap
		);
		assert.equal(marker.trigger, side === 'red' ? 'open-and-close' : 'close');
		if (side === 'red')
			assert.ok(input[1].close < marker.currentVwap && input[1].high < input[0].high);
		else assert.ok(input[1].close > marker.currentVwap && input[1].low > input[0].low);
	}
});

test('a new price extreme with a less extreme deviation does not restart either color', () => {
	const bars = [
		candle(0, { open: 120, high: 125, low: 110, close: 120 }),
		candle(1, {
			open: 126,
			high: 132,
			low: 120,
			close: 130,
			rollingBands: { vwap: 120, bandStd: 10 }
		})
	];
	for (const input of [bars, mirror(bars)])
		assert.equal(calculateSequentialVwaps(input).markers.length, 2);
});

test('red accepts open or close records; cyan accepts close records only; wicks and ties do not trigger', () => {
	for (const [open, close, trigger] of [
		[111, 100, 'open'],
		[100, 111, 'close'],
		[111, 112, 'open-and-close']
	]) {
		const bars = [candle(0), candle(1, { open, close, high: 115 })];
		for (const [input, side] of [
			[bars, 'red'],
			[mirror(bars), 'teal']
		]) {
			const markers = resets(calculateSequentialVwaps(input), side);
			if (side === 'teal' && trigger === 'open') {
				assert.equal(markers.length, 0);
				continue;
			}
			assert.equal(markers.length, 1);
			assert.equal(markers[0].trigger, side === 'red' ? trigger : 'close');
		}
	}
	assert.equal(
		calculateSequentialVwaps([candle(0), candle(1, { high: 200, low: 10 })]).markers.length,
		2
	);
	const equal = [candle(0, { open: 110, close: 110 }), candle(1, { open: 110, close: 110 })];
	assert.equal(calculateSequentialVwaps(equal).markers.length, 2);
});

test('sell records must be above the rolling center and buy records below it', () => {
	const negative = [
		candle(0, { open: 80, high: 90, low: 70, close: 80 }),
		candle(1, { open: 90, high: 100, low: 80, close: 90 })
	];
	assert.equal(resets(calculateSequentialVwaps(negative), 'red').length, 0);
	assert.equal(resets(calculateSequentialVwaps(mirror(negative)), 'teal').length, 0);
});

test('grouping retains the most extreme deviation rather than the highest or lowest price', () => {
	const bars = [
		candle(0),
		candle(1, { open: 120, high: 130, low: 110, close: 125 }),
		candle(2, {
			open: 115,
			high: 120,
			low: 110,
			close: 118,
			rollingBands: { vwap: 90, bandStd: 5 }
		}),
		candle(3, { open: 100, high: 110, low: 90, close: 100 }),
		candle(4, { open: 120, high: 140, low: 110, close: 139 })
	];
	for (const [input, side, key] of [
		[bars, 'red', 'redVwap'],
		[mirror(bars), 'teal', 'tealVwap']
	]) {
		const result = calculateSequentialVwaps(input);
		assert.deepEqual(
			resets(result, side).map((m) => m.index),
			[2, 4]
		);
		assert.deepEqual(
			resets(result, side).map((m) => m.previousAnchorIndex),
			[0, 2]
		);
		assert.deepEqual(
			result.segments.filter((s) => s.side === side).map((s) => [s.anchorIndex, s.endIndex]),
			[
				[0, 1],
				[2, 3],
				[4, 4]
			]
		);
		let sum = 0,
			weight = 0;
		for (let i = 0; i < 2; i++) {
			const b = input[i],
				mid = (b.high + b.low) / 2;
			sum += (b.volume * ((side === 'red' ? b.high : b.low) + mid)) / 2;
			weight += b.volume;
			near(result[key][i], sum / weight);
		}
	}
});

test('live scores can withdraw as bands change even when the candle open stays fixed', () => {
	const bars = [
		candle(0, { open: 110, close: 110 }),
		candle(1, { open: 115, high: 120, close: 116 })
	];
	const renderer = new SequentialVwapRenderer();
	assert.equal(resets(renderer.calculate(bars, { revision: 1 }), 'red')[0].status, 'live');
	bars[1].rollingBands = readyBands({ vwap: 110, bandStd: 10 });
	assert.equal(resets(renderer.calculate(bars, { revision: 2 }), 'red').length, 0);
	bars[1].rollingBands = readyBands();
	bars.push(candle(2));
	assert.equal(resets(renderer.calculate(bars, { revision: 3 }), 'red')[0].status, 'confirmed');
});

test('missing or invalid rolling means cannot produce percentage records', () => {
	for (const rollingBands of [null, { vwap: 0 }, { vwap: -1 }, { vwap: Infinity }, { vwap: NaN }]) {
		const bars = [
			candle(0, { rollingBands }),
			candle(1),
			candle(2, { open: 150, high: 160, close: 150, rollingBands })
		];
		const result = calculateSequentialVwaps(bars);
		assert.deepEqual(
			result.markers.map((m) => m.index),
			[1, 1]
		);
		assert.equal(result.redVwap[0], null);
		assert.ok(Number.isFinite(result.redVwap[2]));
	}
});

test('invalid OHLC, placeholders and zero volume end paths and reseed after the gap', () => {
	for (const patch of [
		{ volume: 0 },
		{ volume: -1 },
		{ isPlaceholder: true },
		{ open: NaN },
		{ close: 200 }
	]) {
		const result = calculateSequentialVwaps([candle(0), candle(1, patch), candle(2)]);
		assert.equal(result.redVwap[1], null);
		assert.equal(result.tealVwap[1], null);
		assert.equal(result.segments[0].endReason, 'gap');
		assert.equal(result.markers.filter((m) => m.reason === 'gap-reseed').length, 2);
	}
	assert.equal(calculateSequentialVwaps([]).markers.length, 0);
});

test('72-candle minimum and active global-deviation exception apply to lines and markers', () => {
	for (const count of [36, 71, 72]) {
		const bars = [
			candle(0, { open: 140, high: 150, low: 130, close: 140 }),
			candle(1, { volume: 0 }),
			...Array.from({ length: count }, (_, i) => candle(i + 2, { open: 110, close: 110 }))
		];
		for (const [input, side] of [
			[bars, 'red'],
			[mirror(bars), 'teal']
		]) {
			const result = calculateSequentialVwaps(input),
				active = result.active[side];
			assert.equal(active.candleCount, count);
			assert.equal(active.visible, count === 72);
			assert.equal(
				result.markers.find((m) => m.side === side && m.index === 2).visible,
				count === 72
			);
		}
	}
	const bars = [
		candle(0),
		candle(1, { open: 120, high: 150, close: 120 }),
		candle(2, { open: 100 }),
		candle(3, { open: 115, high: 120, close: 115, rollingBands: { vwap: 90, bandStd: 5 } })
	];
	const result = calculateSequentialVwaps(bars);
	assert.equal(result.active.red.visibilityReason, 'active-global-extreme');
	near(result.active.red.deviationScore, (100 * (115 - 90)) / 90);
	assert.equal(result.segments.find((s) => s.side === 'red' && s.anchorIndex === 1).visible, false);
});

test('prefix replay excludes future scores and revised band snapshots invalidate cached anchors', () => {
	const bars = Array.from({ length: 100 }, (_, i) =>
		candle(i, { open: 100 + Math.sin(i / 5) * 5, close: 100 + Math.sin(i / 5) * 5 })
	);
	for (const length of [1, 2, 10, 50, 99])
		assert.deepEqual(
			calculateSequentialVwaps(bars, { barCount: length }),
			calculateSequentialVwaps(bars.slice(0, length))
		);
	const renderer = new SequentialVwapRenderer(),
		before = renderer.calculate(bars, { revision: 1 });
	bars[0].rollingBands = readyBands({ vwap: 95, bandStd: 1 });
	assert.notDeepEqual(renderer.calculate(bars, { revision: 2 }).markers, before.markers);
});

test('warmup extremes never set anchor records, then mature rolling moments drive later extremes', () => {
	const rolling = new RollingBands();
	const bars = Array.from({ length: 1442 }, (_, i) => {
		const b =
			i < 2
				? candle(i, { open: 200, high: 200, low: 1, close: 99 + i * 0.0001 })
				: i === 1441
					? candle(i, { open: 100, high: 145, low: 95, close: 140 })
					: candle(i, { open: 100, close: 100, high: i % 2 ? 109 : 111 });
		return { ...b, vwap: 10000, bandStd: 10000, rollingBands: rolling.update(b) };
	});
	assert.ok((100 * (bars[1].open - bars[1].rollingBands.vwap)) / bars[1].rollingBands.vwap > 99);
	const warming = calculateSequentialVwaps(bars, { barCount: 1439 });
	assert.equal(warming.markers.length, 0);
	assert.ok(warming.redVwap.every((v) => v === null));
	const result = calculateSequentialVwaps(bars);
	assert.equal(result.markers[0].index, 1439);
	const marker = resets(result, 'red').at(-1);
	assert.equal(marker.index, 1441);
	assert.equal(marker.visible, true);
	near(
		marker.deviationScore,
		(100 * (140 - bars[1441].rollingBands.vwap)) / bars[1441].rollingBands.vwap
	);
	assert.ok(marker.anchorScore < 1); // The startup percentage extreme was never a record.
});

test('incomplete and zero-volume windows cannot seed or replace an anchor', () => {
	for (const patch of [{ windowCount: 1439 }, { sampleCount: 1439 }, { partial: true }]) {
		const bars = [
			candle(0, { rollingBands: readyBands(patch) }),
			candle(1),
			candle(2, { open: 140, high: 150, close: 140, rollingBands: readyBands(patch) })
		];
		const result = calculateSequentialVwaps(bars);
		assert.deepEqual(
			result.markers.map((m) => m.index),
			[1, 1]
		);
		assert.equal(result.redVwap[0], null);
		assert.ok(Number.isFinite(result.redVwap[2]));
	}
});

test('renderer keeps qualifying circles outside wicks and hides short non-global segments', () => {
	const bars = [
		...Array.from({ length: 72 }, (_, i) => candle(i)),
		candle(72, { open: 108, high: 120, low: 100, close: 119 })
	];
	const paths = [],
		circles = [];
	let path;
	const ctx = {
		save() {},
		restore() {},
		rect() {},
		clip() {},
		setLineDash() {},
		beginPath() {
			path = [];
		},
		moveTo(x, y) {
			path.push([x, y]);
		},
		lineTo(x, y) {
			path.push([x, y]);
		},
		arc(x, y, r) {
			circles.push({ x, y, r, filled: false });
		},
		stroke() {
			if (path.length) paths.push(path);
		},
		fill() {
			circles.at(-1).filled = true;
		}
	};
	const renderer = new SequentialVwapRenderer();
	const render = (input, revision) =>
		renderer.render(
			ctx,
			input,
			{ getVisibleData: () => ({ fromIndex: 0, toIndex: input.length - 1 }), indexToX: (i) => i },
			{ priceToY: (v) => 300 - v },
			{ y: 0, height: 300 },
			400,
			{ revision }
		);
	render(bars, 1);
	assert.equal(paths.length, 3);
	assert.deepEqual(
		circles.map((c) => [c.x, c.y, c.filled]),
		[
			[0, 183, true],
			[0, 217, true],
			[72, 173, false]
		]
	);
	paths.length = 0;
	circles.length = 0;
	render(
		[
			candle(0, { open: 140, high: 150, low: 130, close: 140 }),
			candle(1, { volume: 0 }),
			candle(2)
		],
		2
	);
	assert.equal(paths.length, 0);
	assert.equal(circles.length, 0);
});

test('percentage records are invariant to price units and use the rolling mean as denominator', () => {
	const bars = [
		candle(0, { open: 110, close: 110 }),
		candle(1, { open: 115, high: 120, close: 116 }),
		candle(2)
	];
	const scaled = bars.map((b) => ({
		...b,
		open: b.open * 8,
		high: b.high * 8,
		low: b.low * 8,
		close: b.close * 8,
		rollingBands: readyBands({ vwap: b.rollingBands.vwap * 8, bandStd: b.rollingBands.bandStd * 8 })
	}));
	const summarize = (result) =>
		result.markers.map((m) => [m.side, m.index, m.deviationScore, m.visible]);
	assert.deepEqual(
		summarize(calculateSequentialVwaps(bars)),
		summarize(calculateSequentialVwaps(scaled))
	);
	const b = bars[1],
		pctDistance = (100 * (b.close - b.rollingBands.vwap)) / b.rollingBands.vwap;
	near(resets(calculateSequentialVwaps(bars), 'red')[0].deviationScore, pctDistance);
});

test('a wide candle can set both deviation records with one independent anchor per color', () => {
	const bars = [candle(0), candle(1, { open: 120, high: 130, low: 70, close: 80 }), candle(2)];
	const result = calculateSequentialVwaps(bars);
	for (const side of ['red', 'teal']) {
		assert.equal(resets(result, side).length, 1);
		assert.equal(resets(result, side)[0].index, 1);
		for (let i = 0; i < bars.length; i++)
			assert.equal(
				result.segments.filter((s) => s.side === side && s.anchorIndex <= i && s.endIndex >= i)
					.length,
				1
			);
	}
});

test('a low opening score cannot steal or block the most extreme cyan closing anchor', () => {
	const bars = [
		candle(0, { open: 50, high: 100, low: 40, close: 90 }), // Open -50%, close only -10%.
		candle(1, { open: 100, high: 105, low: 65, close: 70 }), // Close -30%: the cyan winner.
		candle(2, { open: 40, high: 100, low: 30, close: 80 }), // Lower open/low, weaker close: no restart.
		candle(3, { open: 100, high: 105, low: 50, close: 60 }) // Close -40%: next winner.
	];
	const prefix = calculateSequentialVwaps(bars, { barCount: 3 });
	assert.equal(prefix.active.teal.anchorIndex, 1);
	assert.equal(prefix.active.teal.deviationScore, -30);
	assert.equal(prefix.active.teal.visibilityReason, 'active-global-extreme');
	assert.equal(resets(prefix, 'teal')[0].anchorScore, -10);
	assert.equal(resets(prefix, 'teal')[0].trigger, 'close');
	assert.equal(resets(prefix, 'teal')[0].visible, true);
	const full = calculateSequentialVwaps(bars);
	assert.equal(full.active.teal.anchorIndex, 3);
	assert.deepEqual(
		resets(full, 'teal').map((m) => m.index),
		[1, 3]
	);
});

test('consecutive cyan triggers retain the most extreme percentage closing distance, not the most extreme open', () => {
	const bars = [
		candle(0),
		candle(1, { open: 40, high: 100, low: 30, close: 80 }),
		candle(2, { open: 100, high: 110, low: 60, close: 70 }),
		candle(3, { open: 50, high: 100, low: 45, close: 75, rollingBands: { vwap: 120, bandStd: 5 } })
	];
	const result = calculateSequentialVwaps(bars);
	assert.deepEqual(
		resets(result, 'teal').map((m) => [m.index, m.deviationScore, m.trigger, m.visible]),
		[[3, -37.5, 'close', true]]
	);
	assert.deepEqual(
		result.segments.filter((s) => s.side === 'teal').map((s) => [s.anchorIndex, s.endIndex]),
		[
			[0, 2],
			[3, 3]
		]
	);
});

test('fourteen days warm the selected 5m bands but cannot warm a 15m window', () => {
	const store = new MarketDataStore();
	const rows = Array.from({ length: 14 * 24 * 60 }, (_, i) => ({
		candle_open_time: Date.UTC(2026, 9, 1) + i * 60000,
		candle: { open: 100, high: 110 + (Math.floor(i / 5) % 2), low: 90, close: 100, volume: 10 }
	}));
	store.applyHistory(rows);
	const five = store.bars;
	assert.equal(five.length, 4032);
	const result = calculateSequentialVwaps(five);
	assert.equal(result.markers[0].index, 1439);
	assert.ok(result.markers.every((m) => m.index >= 1439));
	store.setTimeframe('15m');
	assert.equal(store.bars.length, 1344);
	assert.equal(calculateSequentialVwaps(store.bars).markers.length, 0);
});

test('percentage scores ignore volatility changes, including zero dispersion in a mature window', () => {
	const bars = [
		candle(0),
		candle(1, { close: 105 }),
		candle(2, { close: 104 }),
		candle(3, { close: 106 })
	];
	const expected = calculateSequentialVwaps(bars);
	assert.deepEqual(
		resets(expected, 'red').map((m) => [m.index, m.deviationScore]),
		[
			[1, 5],
			[3, 6]
		]
	);
	for (const bandStd of [0, 1e-15, 0.1, 1000, null, NaN]) {
		const changed = bars.map((b) => ({ ...b, rollingBands: { ...b.rollingBands, bandStd } }));
		assert.deepEqual(calculateSequentialVwaps(changed), expected);
	}
});
