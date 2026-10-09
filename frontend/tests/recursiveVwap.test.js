import test from 'node:test';
import assert from 'node:assert/strict';
import { calculateRecursiveVwaps } from '../src/lib/indicators/recursiveVwap.js';
import { calculateAnchoredVwap } from '../src/lib/indicators/independentAnchoredVwap.js';
import { RecursiveVwapRenderer } from '../src/lib/chart/renderers/RecursiveVwap.js';
const candle = (i, mid, range = 1) => ({
	time: i * 60000,
	open: mid,
	high: mid + range,
	low: mid - range,
	close: mid,
	volume: 1
});
const sample = () => [10, 12, 18, 13, 9, 11, 25, 14, 8, 13, 20, 12, 10].map((p, i) => candle(i, p));

test('recursive anchors use the lowest later midpoint before a strictly higher midpoint', () => {
	const result = calculateRecursiveVwaps(sample());
	assert.equal(result.roots.find((r) => r.side === 'red').index, 6);
	const red = result.segments.filter((s) => s.side === 'red');
	assert.equal(red.find((s) => s.anchorIndex === 6).endIndex, 8);
	assert.equal(red.find((s) => s.anchorIndex === 2).endIndex, 4);
	assert.ok(
		red
			.find((s) => s.anchorIndex === 6)
			.relationships.some((r) => r.parentIndex === 6 && r.childIndex === 10)
	);
	assert.ok(
		red
			.find((s) => s.anchorIndex === 2)
			.relationships.some((r) => r.parentIndex === 6 && r.childIndex === 2)
	);
});
test('cyan is the exact high/low mirror and uses highest midpoint endpoints', () => {
	const bars = sample();
	const mirrored = bars.map((b) => ({
		...b,
		open: 50 - b.open,
		high: 50 - b.low,
		low: 50 - b.high,
		close: 50 - b.close
	}));
	const red = calculateRecursiveVwaps(bars)
		.segments.filter((s) => s.side === 'red')
		.map((s) => [s.anchorIndex, s.endIndex, s.depth]);
	const cyan = calculateRecursiveVwaps(mirrored)
		.segments.filter((s) => s.side === 'teal')
		.map((s) => [s.anchorIndex, s.endIndex, s.depth]);
	assert.deepEqual(cyan, red);
});
test('VWAP sources retain high/mid and mid/low volume weighting through the inclusive endpoint', () => {
	const bars = sample();
	bars[7].volume = 3;
	const result = calculateRecursiveVwaps(bars);
	for (const segment of result.segments) {
		const inputs = bars.slice(segment.anchorIndex, segment.endIndex + 1);
		const total = inputs.reduce((sum, b) => sum + b.volume, 0);
		const expected =
			inputs.reduce(
				(sum, b) =>
					sum + (b.volume * ((segment.side === 'red' ? b.high : b.low) + (b.high + b.low) / 2)) / 2,
				0
			) / total;
		assert.ok(
			Math.abs(
				calculateAnchoredVwap(
					result.cumulative,
					segment.side,
					segment.anchorIndex,
					segment.endIndex
				) - expected
			) < 1e-10
		);
	}
});
test('recursion continues through all history without a three-per-color or 1440-candle limit', () => {
	const bars = Array.from({ length: 2500 }, (_, i) =>
		candle(i, 100 + Math.sin(i / 5) * (10 + i / 1000))
	);
	const result = calculateRecursiveVwaps(bars);
	for (const side of ['red', 'teal']) {
		const segments = result.segments.filter((s) => s.side === side);
		assert.ok(segments.length > 30);
		assert.ok(segments.some((s) => s.anchorIndex < 500));
		assert.ok(segments.some((s) => s.anchorIndex > 2000));
		assert.equal(new Set(segments.map((s) => s.anchorIndex)).size, segments.length);
	}
});
test('a five-candle swing excludes adjacent slope candles and equal extrema resolve deterministically', () => {
	const bars = [10, 11, 12, 13, 20, 19, 18, 17, 10, 11, 12, 19, 12, 11, 10].map((p, i) =>
		candle(i, p)
	);
	const result = calculateRecursiveVwaps(bars);
	const eligible = new Set(
		result.segments
			.filter((s) => s.side === 'red')
			.flatMap((s) => s.relationships.flatMap((r) => [r.parentIndex, r.childIndex]))
	);
	assert.deepEqual(
		[...eligible].sort((a, b) => a - b),
		[4, 11, 14]
	);
	const tied = [10, 12, 20, 20, 12, 10, 12, 20, 12, 10].map((p, i) => candle(i, p));
	assert.equal(calculateRecursiveVwaps(tied).roots.find((r) => r.side === 'red').index, 2);
	assert.deepEqual(calculateRecursiveVwaps(tied), calculateRecursiveVwaps(tied));
});
test('gaps and invalid values split the map instead of creating bridges', () => {
	for (const patch of [{ isPlaceholder: true }, { high: null }, { volume: NaN }]) {
		const bars = [...sample(), ...sample().map((b) => ({ ...b, time: b.time + 13 * 60000 }))];
		Object.assign(bars[12], patch);
		const result = calculateRecursiveVwaps(bars);
		for (const segment of result.segments)
			assert.ok(segment.endIndex < 12 || segment.anchorIndex > 12);
	}
});
test('replay must build on its available prefix and metadata identifies when the historical map was known', () => {
	const bars = sample(),
		count = 9;
	const prefix = calculateRecursiveVwaps(bars, { barCount: count });
	assert.deepEqual(prefix, calculateRecursiveVwaps(bars.slice(0, count)));
	assert.equal(prefix.knownAtIndex, count - 1);
	assert.equal(prefix.builtThroughCandleTime, bars[count - 1].time);
	assert.equal(prefix.historical, true);
	assert.ok(prefix.segments.every((s) => s.endIndex < count && s.knownAtIndex === count - 1));
	bars[12] = candle(12, 100);
	assert.deepEqual(calculateRecursiveVwaps(bars, { barCount: count }), prefix);
	assert.notDeepEqual(calculateRecursiveVwaps(bars).roots, prefix.roots);
});
test('renderer excludes the forming candle and invalidates on old-candle corrections', () => {
	const bars = sample();
	const renderer = new RecursiveVwapRenderer();
	const before = renderer.calculate(bars, { revision: 1 });
	assert.equal(before.barCount, bars.length - 1);
	bars.at(-1).high = 999;
	assert.deepEqual(renderer.calculate(bars, { revision: 2 }), before);
	bars[2].high = 100;
	const changed = renderer.calculate(bars, { revision: 3 });
	assert.equal(changed.roots.find((r) => r.side === 'red').index, 2);
	assert.equal(renderer.calculate(bars, { revision: 3 }), changed);
});
test('every path stops at its endpoint, paths stay separate and no entry markers are drawn', () => {
	const bars = sample();
	const renderer = new RecursiveVwapRenderer();
	const result = renderer.calculate(bars, { revision: 1 });
	const paths = [];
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
			path.push({ x, y, move: true });
		},
		lineTo(x, y) {
			path.push({ x, y });
		},
		stroke() {
			paths.push(path);
		}
	};
	renderer.render(
		ctx,
		bars,
		{ getVisibleData: () => ({ fromIndex: 0, toIndex: bars.length - 1 }), indexToX: (i) => i },
		{ priceToY: (p) => p },
		{ y: 0, height: 400 },
		500,
		{ revision: 1 }
	);
	assert.equal(paths.length, result.segments.length);
	result.segments.forEach((segment, i) => {
		assert.equal(paths[i][0].x, segment.anchorIndex);
		assert.equal(paths[i].at(-1).x, segment.endIndex);
		assert.equal(paths[i].filter((p) => p.move).length, 1);
	});
});
test('empty, flat, zero-volume and long monotone data remain finite and avoid stack overflow', () => {
	assert.equal(calculateRecursiveVwaps([]).segments.length, 0);
	for (const bars of [
		Array.from({ length: 10 }, (_, i) => candle(i, 100)),
		sample().map((b) => ({ ...b, volume: 0 })),
		Array.from({ length: 20000 }, (_, i) => candle(i, 100 + i))
	]) {
		const result = calculateRecursiveVwaps(bars);
		assert.ok(result.segments.length <= bars.length * 2);
		for (const s of result.segments)
			assert.ok(s.endIndex > s.anchorIndex && s.endIndex < bars.length);
	}
});

const decline = () =>
	[10, 12, 30, 25, 20, 24, 28, 23, 17, 22, 26, 18, 12, 16, 21, 10, 6, 9, 14].map((p, i) =>
		candle(i, p)
	);
test('the dominant red VWAP crosses intermediate lower peaks and reaches the bottom of the full decline', () => {
	const bars = decline(),
		result = calculateRecursiveVwaps(bars);
	const root = result.segments.find((s) => s.side === 'red' && s.anchorIndex === 2);
	assert.equal(root.endIndex, 16);
	assert.equal(root.searchEndIndex, bars.length - 1);
	assert.equal(root.invalidatedAtIndex, null);
	assert.equal(result.segments.find((s) => s.side === 'red' && s.anchorIndex === 6).endIndex, 16);
	const prefix = calculateRecursiveVwaps(bars, { barCount: 11 });
	assert.equal(prefix.segments.find((s) => s.side === 'red' && s.anchorIndex === 2).endIndex, 8);
});
test('cyan likewise crosses higher troughs until the highest later midpoint', () => {
	const bars = decline().map((b) => ({
		...b,
		high: 50 - b.low,
		low: 50 - b.high,
		close: 50 - b.close
	}));
	const result = calculateRecursiveVwaps(bars);
	const root = result.segments.find((s) => s.side === 'teal' && s.anchorIndex === 2);
	assert.equal(root.endIndex, 16);
	assert.equal(root.invalidatedAtIndex, null);
});
test('wick extremes do not terminate or outrank a midpoint anchor; equal midpoints do not terminate it', () => {
	const bars = decline();
	Object.assign(bars[6], { high: 45, low: 5, close: 25 }); // Highest wick, lower midpoint than index 2.
	const result = calculateRecursiveVwaps(bars);
	assert.equal(result.roots.find((r) => r.side === 'red').index, 2);
	assert.equal(result.segments.find((s) => s.side === 'red' && s.anchorIndex === 2).endIndex, 16);
	bars[6] = candle(6, 30);
	const equal = calculateRecursiveVwaps(bars).segments.find(
		(s) => s.side === 'red' && s.anchorIndex === 2
	);
	assert.equal(equal.invalidatedAtIndex, null);
	assert.equal(equal.endIndex, 16);
});
test('a higher midpoint limits a red search even when that candle is not a swing peak', () => {
	const bars = sample();
	bars[5] = candle(5, 19);
	const red = calculateRecursiveVwaps(bars).segments.find(
		(s) => s.side === 'red' && s.anchorIndex === 2
	);
	assert.equal(red.invalidatedAtIndex, 5);
	assert.equal(red.searchEndIndex, 4);
	assert.equal(red.endIndex, 4);
	const mirror = bars.map((b) => ({
		...b,
		high: 50 - b.low,
		low: 50 - b.high,
		close: 50 - b.close
	}));
	const cyan = calculateRecursiveVwaps(mirror).segments.find(
		(s) => s.side === 'teal' && s.anchorIndex === 2
	);
	assert.equal(cyan.invalidatedAtIndex, 5);
	assert.equal(cyan.endIndex, 4);
});
test('a continuing fall can end at the latest closed candle, but never bridges a missing candle', () => {
	const bars = decline().slice(0, 17);
	assert.equal(
		calculateRecursiveVwaps(bars).segments.find((s) => s.side === 'red' && s.anchorIndex === 2)
			.endIndex,
		16
	);
	bars[12].isPlaceholder = true;
	const bounded = calculateRecursiveVwaps(bars).segments.find(
		(s) => s.side === 'red' && s.anchorIndex === 2
	);
	assert.equal(bounded.endIndex, 8);
	assert.equal(bounded.searchEndIndex, 11);
});
