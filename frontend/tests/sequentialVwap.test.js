import test from 'node:test';
import assert from 'node:assert/strict';
import { calculateSequentialVwaps } from '../src/lib/indicators/sequentialVwap.js';
import { SequentialVwapRenderer } from '../src/lib/chart/renderers/SequentialVwap.js';
const candle = (i, extra = {}) => ({
	time: i * 60000,
	open: 100,
	high: 110,
	low: 90,
	close: 100,
	volume: 1,
	...extra
});
const resets = (result, side) =>
	result.markers.filter((m) => m.side === side && m.reason === 'body-break');

test('sources volume-weight high/mid and mid/low and maintain one active anchor per color', () => {
	const bars = [candle(0), candle(1, { high: 108, low: 92, volume: 3 })];
	const result = calculateSequentialVwaps(bars);
	assert.deepEqual(result.redVwap, [105, 104.25]);
	assert.deepEqual(result.tealVwap, [95, 95.75]);
	assert.equal(result.segments.length, 2);
	assert.equal(result.markers.length, 2);
	assert.equal(result.active.red.anchorIndex, 0);
	assert.equal(result.active.teal.anchorIndex, 0);
});
test('open-only and close-only red breaches restart at that candle and end the old segment before it', () => {
	for (const [patch, trigger] of [
		[{ open: 112, high: 114, low: 100, close: 103, volume: 3 }, 'open'],
		[{ open: 104, high: 114, low: 100, close: 113, volume: 3 }, 'close']
	]) {
		const result = calculateSequentialVwaps([candle(0), candle(1, patch)]);
		assert.equal(resets(result, 'red').length, 1);
		assert.equal(resets(result, 'red')[0].trigger, trigger);
		const red = result.segments.filter((s) => s.side === 'red');
		assert.deepEqual(
			red.map((s) => [s.anchorIndex, s.endIndex]),
			[
				[0, 0],
				[1, 1]
			]
		);
		assert.equal(red[0].closedAtIndex, 1);
		assert.equal(red[0].endReason, 'restarted');
		assert.equal(result.redVwap[1], 110.5);
		assert.equal(resets(result, 'teal').length, 0);
	}
});
test('cyan open/close restart rules mirror red exactly', () => {
	const bars = [candle(0), candle(1, { open: 104, high: 114, low: 100, close: 113, volume: 3 })];
	const mirror = bars.map((b) => ({
		...b,
		open: 200 - b.open,
		high: 200 - b.low,
		low: 200 - b.high,
		close: 200 - b.close
	}));
	const result = calculateSequentialVwaps(mirror);
	assert.equal(resets(result, 'teal').length, 1);
	assert.equal(resets(result, 'teal')[0].trigger, 'close');
	assert.equal(result.tealVwap[1], 89.5);
	assert.equal(resets(result, 'red').length, 0);
});
test('wicks and equality cannot restart a line', () => {
	const wick = calculateSequentialVwaps([
		candle(0),
		candle(1, { high: 150, low: 90, open: 100, close: 101 })
	]);
	assert.equal(wick.markers.length, 2);
	const equal = calculateSequentialVwaps(
		[0, 1, 2].map((i) => candle(i, { open: 100, high: 100, low: 100, close: 100 }))
	);
	assert.equal(equal.markers.length, 2);
});
test('both open and close breaching create just one reset, without retesting the new VWAP', () => {
	const result = calculateSequentialVwaps([
		candle(0),
		candle(1, { open: 112, high: 114, low: 100, close: 113 })
	]);
	const markers = resets(result, 'red');
	assert.equal(markers.length, 1);
	assert.equal(markers[0].trigger, 'open-and-close');
	assert.equal(result.redVwap[1], 110.5);
	assert.ok(113 > result.redVwap[1]); // Still above the replacement, but never recurse on this candle.
});
test('a wide body may reset both independent colors, once each, with no overlapping segments', () => {
	const bars = [candle(0), candle(1, { open: 112, high: 114, low: 86, close: 88 }), candle(2)];
	const result = calculateSequentialVwaps(bars);
	for (const side of ['red', 'teal']) {
		assert.equal(resets(result, side).filter((m) => m.index === 1).length, 1);
		for (let i = 0; i < bars.length; i++)
			assert.equal(
				result.segments.filter((s) => s.side === side && s.anchorIndex <= i && s.endIndex >= i)
					.length,
				1
			);
	}
});
test('live close breaches can withdraw, open breaches persist, and confirmations stay on their own candle', () => {
	const renderer = new SequentialVwapRenderer();
	const bars = [candle(0), candle(1, { open: 104, high: 114, low: 100, close: 113 })];
	assert.equal(resets(renderer.calculate(bars, { revision: 1 }), 'red')[0].status, 'live');
	bars[1].close = 103;
	assert.equal(resets(renderer.calculate(bars, { revision: 2 }), 'red').length, 0);
	bars[1].open = 112;
	assert.equal(resets(renderer.calculate(bars, { revision: 3 }), 'red')[0].trigger, 'open');
	bars.push(candle(2, { open: 104, high: 108, low: 100, close: 104 }));
	const confirmed = resets(renderer.calculate(bars, { revision: 4 }), 'red')[0];
	assert.equal(confirmed.index, 1);
	assert.equal(confirmed.status, 'confirmed');
});
test('prefix replay uses only supplied candles and data revisions replace earlier calculations', () => {
	const bars = Array.from({ length: 100 }, (_, i) => {
		const p = 100 + Math.sin(i / 5) * 15;
		return candle(i, { open: p, high: p + 2, low: p - 2, close: p, volume: 1 + (i % 5) });
	});
	for (const length of [1, 2, 10, 50, 99]) {
		const prefix = calculateSequentialVwaps(bars, { barCount: length });
		assert.deepEqual(prefix, calculateSequentialVwaps(bars.slice(0, length)));
	}
	const renderer = new SequentialVwapRenderer();
	const before = renderer.calculate(bars, { revision: 1 });
	bars[0].high += 100;
	assert.notDeepEqual(renderer.calculate(bars, { revision: 2 }).redVwap, before.redVwap);
});
test('invalid or zero-volume candles break paths and reseed without bridging unavailable data', () => {
	for (const patch of [
		{ isPlaceholder: true },
		{ volume: 0 },
		{ open: NaN },
		{ close: 120 },
		{ volume: -1 }
	]) {
		const result = calculateSequentialVwaps([candle(0), candle(1, patch), candle(2)]);
		assert.equal(result.redVwap[1], null);
		assert.equal(result.tealVwap[1], null);
		assert.equal(result.segments[0].endReason, 'gap');
		assert.equal(
			result.markers.filter((m) => m.index === 2 && m.reason === 'gap-reseed').length,
			2
		);
	}
	assert.equal(calculateSequentialVwaps([]).markers.length, 0);
});
test('renderer draws only qualifying paths and circles outside candle wicks', () => {
	const bars = [
		...Array.from({ length: 72 }, (_, i) => candle(i)),
		candle(72, { open: 108, high: 120, low: 100, close: 119 })
	];
	const renderer = new SequentialVwapRenderer();
	const result = renderer.calculate(bars, { revision: 1 });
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
	renderer.render(
		ctx,
		bars,
		{ getVisibleData: () => ({ fromIndex: 0, toIndex: bars.length - 1 }), indexToX: (i) => i },
		{ priceToY: (v) => 300 - v },
		{ y: 0, height: 300 },
		400,
		{ revision: 1 }
	);
	assert.equal(paths.length, result.segments.length);
	assert.deepEqual(
		circles.map((c) => [c.x, c.y, c.filled]),
		[
			[0, 183, true],
			[0, 217, true],
			[72, 173, false]
		]
	);
	const redSegments = result.segments.filter((s) => s.side === 'red');
	assert.deepEqual(
		redSegments.map((s) => [s.anchorIndex, s.endIndex]),
		[
			[0, 71],
			[72, 72]
		]
	);
	paths.length = 0;
	circles.length = 0;
	renderer.render(
		ctx,
		[
			candle(0),
			candle(1, { high: 150 }),
			candle(2, { open: 112, high: 114, low: 100, close: 113 })
		],
		{ getVisibleData: () => ({ fromIndex: 0, toIndex: 2 }), indexToX: (i) => i },
		{ priceToY: (v) => 300 - v },
		{ y: 0, height: 300 },
		400,
		{ revision: 2 }
	);
	// Both red segments are short; the global high is an unanchored wick at index 1.
	assert.equal(paths.length, 1);
	assert.deepEqual(
		circles.map((c) => [c.x, c.y]),
		[[0, 217]]
	);
});

const mirrorBars = (bars) =>
	bars.map((b) => ({
		...b,
		open: 300 - b.open,
		high: 300 - b.low,
		low: 300 - b.high,
		close: 300 - b.close
	}));

test('consecutive triggers retain only the extreme anchor and extend the preceding VWAP without gaps', () => {
	const bars = [
		candle(0),
		candle(1),
		candle(2, { open: 108, high: 120, low: 100, close: 119, volume: 2 }),
		candle(3, { open: 121, high: 123, low: 110, close: 122, volume: 3 }),
		candle(4, { open: 119, high: 125, low: 105, close: 124, volume: 4 }),
		candle(5, { open: 110, high: 120, low: 100, close: 110 }),
		candle(6, { open: 120, high: 130, low: 110, close: 129 })
	];
	for (const [input, side, key] of [
		[bars, 'red', 'redVwap'],
		[mirrorBars(bars), 'teal', 'tealVwap']
	]) {
		const result = calculateSequentialVwaps(input);
		assert.deepEqual(
			result.markers.filter((m) => m.side === side).map((m) => m.index),
			[0, 4, 6]
		);
		assert.deepEqual(
			result.segments.filter((s) => s.side === side).map((s) => [s.anchorIndex, s.endIndex]),
			[
				[0, 3],
				[4, 5],
				[6, 6]
			]
		);
		assert.deepEqual(
			resets(result, side).map((m) => m.previousAnchorIndex),
			[0, 4]
		);
		let weight = 0,
			total = 0;
		for (let i = 0; i < 4; i++) {
			const b = input[i],
				mid = (b.high + b.low) / 2;
			weight += b.volume;
			total += (b.volume * ((side === 'red' ? b.high : b.low) + mid)) / 2;
			assert.ok(Math.abs(result[key][i] - total / weight) < 1e-10);
		}
		const prefix = calculateSequentialVwaps(input, { barCount: 4 });
		assert.deepEqual(
			resets(prefix, side).map((m) => m.index),
			[3]
		);
	}
});

test('equal extremes keep the earlier anchor and gaps break consecutive trigger groups', () => {
	const bars = [
		candle(0),
		candle(1, { open: 108, high: 120, low: 100, close: 119 }),
		candle(2, { open: 119, high: 120, low: 110, close: 119 }),
		candle(3, { volume: 0 }),
		candle(4),
		candle(5, { open: 108, high: 120, low: 100, close: 119 })
	];
	for (const [input, side] of [
		[bars, 'red'],
		[mirrorBars(bars), 'teal']
	]) {
		const result = calculateSequentialVwaps(input);
		assert.deepEqual(
			resets(result, side).map((m) => m.index),
			[1, 5]
		);
		assert.equal(
			result.segments.find((s) => s.side === side && s.anchorIndex === 1).endReason,
			'gap'
		);
	}
});

test('a live more-extreme restart replaces the group circle and withdrawing it restores the earlier anchor', () => {
	const bars = [
		candle(0),
		candle(1, { open: 108, high: 120, low: 100, close: 119 }),
		candle(2, { open: 110, high: 125, low: 100, close: 124 })
	];
	const renderer = new SequentialVwapRenderer();
	let result = renderer.calculate(bars, { revision: 1 });
	assert.deepEqual(
		resets(result, 'red').map((m) => [m.index, m.status]),
		[[2, 'live']]
	);
	bars[2].close = 110;
	result = renderer.calculate(bars, { revision: 2 });
	assert.deepEqual(
		resets(result, 'red').map((m) => [m.index, m.status]),
		[[1, 'confirmed']]
	);
});

test('visibility requires 72 candles for active and completed non-global anchors on both sides', () => {
	for (const count of [36, 71, 72]) {
		const bars = [
			candle(0),
			candle(1, { high: 150 }),
			candle(2, { open: 136, high: 140, low: 100, close: 139 }),
			...Array.from({ length: count - 1 }, (_, i) =>
				candle(i + 3, { open: 120, high: 130, low: 110, close: 120 })
			)
		];
		for (const [input, side] of [
			[bars, 'red'],
			[mirrorBars(bars), 'teal']
		]) {
			for (const completed of [false, true]) {
				const next = candle(bars.length, { open: 141, high: 145, low: 120, close: 144 });
				const data = completed ? [...input, side === 'red' ? next : mirrorBars([next])[0]] : input;
				const result = calculateSequentialVwaps(data);
				const segment = result.segments.find((s) => s.side === side && s.anchorIndex === 2);
				assert.equal(segment.candleCount, count);
				assert.equal(segment.visible, count === 72);
				assert.equal(segment.visibilityReason, count === 72 ? 'minimum-duration' : null);
				assert.equal(
					result.markers.find((m) => m.side === side && m.index === 2).visible,
					count === 72
				);
				assert.ok((side === 'red' ? result.redVwap : result.tealVwap).every(Number.isFinite));
			}
		}
	}
});

test('only active global-extreme anchors bypass duration, including live and tied extremes', () => {
	const bars = [
		candle(0),
		candle(1, { open: 108, high: 120, low: 100, close: 119 }),
		candle(2, { open: 110, high: 130, low: 105, close: 110 })
	];
	for (const [input, side] of [
		[bars, 'red'],
		[mirrorBars(bars), 'teal']
	]) {
		const result = calculateSequentialVwaps(input, { barCount: 2, closedBarCount: 1 });
		assert.equal(result.active[side].visibilityReason, 'active-global-extreme');
		assert.equal(resets(result, side)[0].visible, true);
		assert.equal(resets(result, side)[0].status, 'live');
		const next = candle(3, { open: 116, high: 125, low: 110, close: 124 });
		const extended = [...input, side === 'red' ? next : mirrorBars([next])[0]];
		const closed = calculateSequentialVwaps(extended);
		assert.equal(
			closed.segments.find((s) => s.side === side && s.anchorIndex === 1).visible,
			false
		);
		assert.equal(closed.active[side].visible, false);
		if (side === 'red') extended[3].high = 130;
		else extended[3].low = 170;
		assert.equal(
			calculateSequentialVwaps(extended).active[side].visibilityReason,
			'active-global-extreme'
		);
	}
});

test('duration uses the grouped anchor and global extremes ignore unavailable bars', () => {
	const bars = [
		candle(0, { high: 1000, volume: 0 }),
		candle(1),
		...Array.from({ length: 20 }, (_, i) =>
			candle(i + 2, { open: 119 + 2 * i, high: 120 + 2 * i, low: 100, close: 119 + 2 * i })
		),
		candle(22, { open: 160, high: 165, low: 100, close: 164 })
	];
	const result = calculateSequentialVwaps(bars);
	assert.equal(result.active.red.anchorIndex, 22);
	assert.equal(result.active.red.candleCount, 1);
	assert.equal(result.active.red.visibilityReason, 'active-global-extreme');
	assert.equal(resets(result, 'red').length, 1);
});

test('a restart requires the same open or close to clear both the VWAP and anchor extreme', () => {
	for (const patch of [
		{ open: 108, high: 115, low: 100, close: 109 }, // Above VWAP, below anchor high.
		{ open: 110, high: 115, low: 100, close: 110 }, // Equality with anchor high.
		{ open: 100, high: 200, low: 100, close: 111 }, // Above anchor high, below updated VWAP.
		{ open: 100, high: 150, low: 80, close: 100 } // Only wicks breach anchor extremes.
	]) {
		const bars = [candle(0), candle(1, patch)];
		for (const input of [bars, mirrorBars(bars)]) {
			assert.equal(calculateSequentialVwaps(input).markers.length, 2);
		}
	}
});

test('nonconsecutive restarts compare with the latest retained anchor, in oldest-to-newest order', () => {
	const bars = [
		candle(0),
		candle(1, { open: 108, high: 120, low: 100, close: 119 }),
		candle(2, { open: 116, high: 118, low: 105, close: 117 }),
		candle(3, { open: 119, high: 125, low: 105, close: 124 })
	];
	for (const [input, side, limits] of [
		[bars, 'red', [110, 120]],
		[mirrorBars(bars), 'teal', [190, 180]]
	]) {
		const markers = resets(calculateSequentialVwaps(input), side);
		assert.deepEqual(
			markers.map((m) => m.index),
			[1, 3]
		);
		assert.deepEqual(
			markers.map((m) => m.anchorLimit),
			limits
		);
		assert.deepEqual(
			markers.map((m) => m.previousAnchorIndex),
			[0, 1]
		);
	}
});
