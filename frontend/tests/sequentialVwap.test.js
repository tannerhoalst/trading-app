import test from 'node:test';
import assert from 'node:assert/strict';
import { calculateSequentialVwaps } from '../../packages/market-features/sequentialVwap.js';
import { SequentialVwapRenderer } from '../src/lib/chart/renderers/SequentialVwap.js';
import { buildFeatureBars } from '../../packages/market-features/index.js';
import { RollingBands } from '../../packages/market-features/rollingBands.js';

const readyBands = (extra = {}) => ({
	windowCount: 1440,
	sampleCount: 1440,
	partial: false,
	vwap: 100,
	bandStd: 10,
	upperBand: 125,
	lowerBand: 75,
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
	result.markers.filter((m) => m.side === side && m.reason === 'outer-band');
const mirror = (bars) =>
	bars.map((b) => ({
		...b,
		open: 300 - b.open,
		high: 300 - b.low,
		low: 300 - b.high,
		close: 300 - b.close,
		rollingBands: b.rollingBands
			? {
					...b.rollingBands,
					vwap: 300 - b.rollingBands.vwap,
					upperBand: 300 - b.rollingBands.lowerBand,
					lowerBand: 300 - b.rollingBands.upperBand
				}
			: null
	}));
const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-10, `${a} != ${b}`);

// Every trigger behavior is checked in both directions.
const sides = (bars) => [
	[bars, 'red', 'redVwap'],
	[mirror(bars), 'teal', 'tealVwap']
];

test('line sources remain volume-weighted high/mid and mid/low', () => {
	const result = calculateSequentialVwaps([
		candle(0),
		candle(1, { high: 108, low: 92, volume: 3 })
	]);
	assert.deepEqual(result.redVwap, [105, 104.25]);
	assert.deepEqual(result.tealVwap, [95, 95.75]);
	assert.equal(result.segments.length, 2);
});

test('wicks trigger beyond both the outer band and previous VWAP; touching the band does not', () => {
	for (const [bars, side] of sides([
		candle(0),
		candle(1, { high: 125 }),
		candle(2, { high: 130 }),
		candle(3)
	])) {
		const result = calculateSequentialVwaps(bars);
		assert.deepEqual(
			resets(result, side).map((m) => m.index),
			[2]
		);
		const marker = resets(result, side)[0];
		assert.equal(marker.previousAnchorIndex, 0);
		assert.equal(marker.status, 'confirmed');
		assert.ok(
			side === 'red'
				? marker.extremePrice > marker.referenceVwap
				: marker.extremePrice < marker.referenceVwap
		);
	}
});

test('outer-band excursions cannot restart on the wrong side of the previous VWAP', () => {
	const bars = [
		candle(0, {
			open: 200,
			high: 210,
			low: 190,
			close: 200,
			rollingBands: { vwap: 200, upperBand: 225, lowerBand: 175 }
		}),
		candle(1, { high: 130 }),
		candle(2)
	];
	for (const [input, side] of sides(bars))
		assert.equal(resets(calculateSequentialVwaps(input), side).length, 0);
});

test('a whole outside run retains its wick extreme, including non-record intervening candles and ties', () => {
	const bars = [
		candle(0),
		candle(1, { high: 140 }),
		candle(2, { high: 130 }),
		candle(3, { high: 150 }),
		candle(4, { high: 150 }),
		candle(5),
		candle(6, { high: 145 })
	];
	for (const [input, side, values] of sides(bars)) {
		const result = calculateSequentialVwaps(input);
		assert.deepEqual(
			resets(result, side).map((m) => m.index),
			[3, 6]
		);
		assert.deepEqual(
			resets(result, side).map((m) => m.previousAnchorIndex),
			[0, 3]
		);
		assert.deepEqual(
			result.segments.filter((s) => s.side === side).map((s) => [s.anchorIndex, s.endIndex]),
			[
				[0, 2],
				[3, 5],
				[6, 6]
			]
		);
		let weight = 0,
			sum = 0;
		for (let i = 0; i < 3; i++) {
			const bar = input[i],
				mid = (bar.high + bar.low) / 2;
			weight += bar.volume;
			sum += (bar.volume * (mid + (side === 'red' ? bar.high : bar.low))) / 2;
			near(result[values][i], sum / weight);
		}
		assert.equal(resets(result, side)[0].status, 'confirmed');
		assert.equal(resets(result, side)[1].status, 'live');
	}
});

test('the previous line extends through the group and is not replaced as the comparison baseline', () => {
	const bars = [
		candle(0),
		candle(1, { high: 140, volume: 2 }),
		candle(2, { high: 130, volume: 3 }),
		candle(3, { high: 150, volume: 4 })
	];
	for (const [input, side] of sides(bars)) {
		const marker = resets(calculateSequentialVwaps(input), side)[0];
		const source = (b) => ((b.high + b.low) / 2 + (side === 'red' ? b.high : b.low)) / 2;
		near(marker.priorVwap, input.slice(0, 3).reduce((s, b) => s + source(b) * b.volume, 0) / 6);
		near(marker.referenceVwap, input.reduce((s, b) => s + source(b) * b.volume, 0) / 10);
	}
});

test('an initially rejected run can qualify at a later new wick extreme', () => {
	const bars = [
		candle(0, {
			open: 140,
			high: 150,
			low: 130,
			close: 140,
			rollingBands: { vwap: 140, upperBand: 165, lowerBand: 115 }
		}),
		candle(1, { high: 130 }),
		candle(2, { high: 160 }),
		candle(3)
	];
	for (const [input, side] of sides(bars))
		assert.deepEqual(
			resets(calculateSequentialVwaps(input), side).map((m) => m.index),
			[2]
		);
});

test('the first mature candle can begin an excursion whose seed follows the wick extreme', () => {
	for (const [input, side] of sides([
		candle(0, { high: 130 }),
		candle(1, { high: 150 }),
		candle(2, { high: 140 }),
		candle(3)
	])) {
		const result = calculateSequentialVwaps(input);
		const markers = result.markers.filter((m) => m.side === side);
		assert.equal(markers.length, 1);
		assert.equal(markers[0].index, 1);
		assert.equal(markers[0].reason, 'seed');
		assert.equal(markers[0].status, 'confirmed');
	}
});

test('live groups stay provisional until the first inside candle closes and corrections can withdraw an anchor', () => {
	const bars = [candle(0), candle(1, { high: 140 }), candle(2, { high: 130 })];
	const calculate = (bars) => calculateSequentialVwaps(bars, { closedBarCount: bars.length - 1 });
	assert.equal(resets(calculate(bars, { revision: 1 }), 'red')[0].status, 'live');
	bars.push(candle(3));
	assert.equal(resets(calculate(bars, { revision: 2 }), 'red')[0].status, 'live');
	bars.push(candle(4));
	assert.equal(resets(calculate(bars, { revision: 3 }), 'red')[0].status, 'confirmed');
	bars[1].high = 120;
	bars[2].high = 120;
	assert.equal(resets(calculate(bars, { revision: 4 }), 'red').length, 0);
});

test('moving bands, not old percentage-distance records, determine qualification', () => {
	const bars = [candle(0), candle(1, { high: 150 }), candle(2), candle(3, { high: 145 })];
	assert.deepEqual(
		resets(calculateSequentialVwaps(bars), 'red').map((m) => m.index),
		[1, 3]
	);
	bars[3].rollingBands.upperBand = 160;
	assert.deepEqual(
		resets(calculateSequentialVwaps(bars), 'red').map((m) => m.index),
		[1]
	);
});

test('unready or invalid bands cannot seed or restart, but existing VWAPs keep accumulating', () => {
	for (const patch of [
		null,
		{ vwap: 0 },
		{ upperBand: NaN },
		{ lowerBand: Infinity },
		{ upperBand: 99 },
		{ lowerBand: 101 },
		{ windowCount: 1439 },
		{ sampleCount: 1439 },
		{ partial: true }
	]) {
		const bars = [
			candle(0, { rollingBands: patch }),
			candle(1),
			candle(2, { high: 160, rollingBands: patch })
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

test('invalid OHLC, placeholders, and zero volume break paths and groups before reseeding', () => {
	for (const patch of [
		{ volume: 0 },
		{ volume: -1 },
		{ isPlaceholder: true },
		{ open: NaN },
		{ close: 200 }
	]) {
		const result = calculateSequentialVwaps([
			candle(0),
			candle(1, { high: 150 }),
			candle(2, patch),
			candle(3)
		]);
		assert.equal(result.redVwap[2], null);
		assert.equal(result.tealVwap[2], null);
		assert.equal(
			result.segments.find((s) => s.side === 'red' && s.anchorIndex === 1).endReason,
			'gap'
		);
		assert.equal(result.markers.filter((m) => m.reason === 'gap-reseed').length, 2);
	}
	assert.equal(calculateSequentialVwaps([]).markers.length, 0);
});

test('a wide wick candle can start independent excursions on both sides without overlapping lines', () => {
	const bars = [candle(0), candle(1, { high: 140, low: 60 }), candle(2)];
	const result = calculateSequentialVwaps(bars);
	for (const side of ['red', 'teal']) {
		assert.equal(resets(result, side).length, 1);
		for (let i = 0; i < bars.length; i++)
			assert.equal(
				result.segments.filter((s) => s.side === side && s.anchorIndex <= i && s.endIndex >= i)
					.length,
				1
			);
	}
});

test('visibility keeps the 72-candle minimum with an active global wick-extreme exception', () => {
	for (const count of [71, 72]) {
		const bars = [
			candle(0, { high: 160 }),
			candle(1, { volume: 0 }),
			...Array.from({ length: count }, (_, i) => candle(i + 2))
		];
		assert.equal(calculateSequentialVwaps(bars).active.red.visible, count === 72);
	}
	const result = calculateSequentialVwaps([
		candle(0),
		candle(1, { high: 150 }),
		candle(2),
		candle(3, { high: 140 })
	]);
	assert.equal(result.active.red.visible, false);
	const extreme = calculateSequentialVwaps([candle(0), candle(1, { high: 150 })]);
	assert.equal(extreme.active.red.visibilityReason, 'active-global-extreme');
	assert.equal(extreme.markers.find((m) => m.side === 'red' && m.index === 1).visible, true);
});

test('prefix replay sees only known wick extremes and price-unit scaling preserves anchors', () => {
	const bars = [
		candle(0),
		candle(1, { high: 140 }),
		candle(2, { high: 130 }),
		candle(3, { high: 150 }),
		candle(4)
	];
	for (let length = 0; length <= bars.length; length++)
		assert.deepEqual(
			calculateSequentialVwaps(bars, { barCount: length }),
			calculateSequentialVwaps(bars.slice(0, length))
		);
	assert.equal(calculateSequentialVwaps(bars, { barCount: 3 }).active.red.anchorIndex, 1);
	assert.equal(calculateSequentialVwaps(bars).active.red.anchorIndex, 3);
	const scaled = bars.map((b) => ({
		...b,
		open: b.open * 8,
		high: b.high * 8,
		low: b.low * 8,
		close: b.close * 8,
		rollingBands: {
			...b.rollingBands,
			vwap: b.rollingBands.vwap * 8,
			upperBand: b.rollingBands.upperBand * 8,
			lowerBand: b.rollingBands.lowerBand * 8
		}
	}));
	const summary = (result) => result.markers.map((m) => [m.side, m.index, m.visible, m.status]);
	assert.deepEqual(
		summary(calculateSequentialVwaps(bars)),
		summary(calculateSequentialVwaps(scaled))
	);
});

test('startup extremes cannot participate before the full rolling window is ready', () => {
	const rolling = new RollingBands();
	const bars = Array.from({ length: 2018 }, (_, i) => {
		const bar = candle(i, i === 0 ? { high: 500 } : i === 1441 ? { high: 145 } : {});
		return { ...bar, rollingBands: rolling.update(bar) };
	});
	assert.equal(calculateSequentialVwaps(bars, { barCount: 1439 }).markers.length, 0);
	const result = calculateSequentialVwaps(bars);
	assert.ok(result.markers.every((m) => m.index >= 1439));
	assert.equal(result.active.red.anchorIndex, 1441);
	assert.equal(result.active.red.visible, true);
});

test('fourteen days warm selected 5m bands but not a 15m window', () => {
	const minutes = Array.from({ length: 14 * 24 * 60 }, (_, i) => ({
		time: Date.UTC(2026, 9, 1) + i * 60000,
		open: 100,
		high: 110 + (Math.floor(i / 5) % 2),
		low: 90,
		close: 100,
		volume: 10
	}));
	assert.ok(
		calculateSequentialVwaps(buildFeatureBars(minutes, '5m').bars).markers.every(
			(m) => m.index >= 1439
		)
	);
	assert.equal(calculateSequentialVwaps(buildFeatureBars(minutes, '15m').bars).markers.length, 0);
});

test('renderer puts provisional wick-extreme circles outside wicks and fills them after group confirmation', () => {
	const circles = [];
	const ctx = {
		save() {},
		restore() {},
		rect() {},
		clip() {},
		setLineDash() {},
		beginPath() {},
		moveTo() {},
		lineTo() {},
		arc(x, y, r) {
			circles.push({ x, y, r, filled: false });
		},
		stroke() {},
		fill() {
			circles.at(-1).filled = true;
		}
	};
	const renderer = new SequentialVwapRenderer();
	const render = (bars, revision) => {
		const { redVwap, tealVwap, ...overlay } = calculateSequentialVwaps(bars, {
			closedBarCount: bars.length - 1
		});
		bars.forEach((bar, i) => {
			bar.sequentialVwap = { red: redVwap[i], teal: tealVwap[i] };
		});
		renderer.setSnapshot(overlay);
		renderer.render(
			ctx,
			bars,
			{ getVisibleData: () => ({ fromIndex: 0, toIndex: bars.length - 1 }), indexToX: (i) => i },
			{ priceToY: (v) => 300 - v },
			{ y: 0, height: 300 },
			400,
			{ revision }
		);
	};
	const bars = [candle(0), candle(1, { high: 150, low: 50 }), candle(2)];
	render(bars, 1);
	assert.deepEqual(
		circles.map((c) => [c.x, c.y, c.filled]),
		[
			[1, 143, false],
			[1, 257, false]
		]
	);
	circles.length = 0;
	bars.push(candle(3));
	render(bars, 2);
	assert.deepEqual(
		circles.map((c) => [c.x, c.y, c.filled]),
		[
			[1, 143, true],
			[1, 257, true]
		]
	);
});
