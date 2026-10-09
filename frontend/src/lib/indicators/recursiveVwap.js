import { buildCumulativeColoredPrices } from './independentAnchoredVwap.js';

export const SWING_RADIUS = 2;
const validBar = (bar) =>
	bar &&
	!bar.isPlaceholder &&
	[bar.high, bar.low].every((v) => Number.isFinite(v) && v > 0) &&
	bar.high >= bar.low &&
	Number.isFinite(bar.volume) &&
	bar.volume >= 0;

/** Range extrema with deterministic (earliest) tie-breaking; no recursive call stack. */
class ExtremeIndexTree {
	constructor(values, maximum) {
		this.values = values;
		this.maximum = maximum;
		this.size = 2 ** Math.ceil(Math.log2(Math.max(1, values.length)));
		this.tree = new Int32Array(this.size * 2).fill(-1);
		for (let i = 0; i < values.length; i++)
			if (Number.isFinite(values[i])) this.tree[this.size + i] = i;
		for (let i = this.size - 1; i > 0; i--)
			this.tree[i] = this.choose(this.tree[i * 2], this.tree[i * 2 + 1]);
	}
	choose(a, b) {
		if (a < 0) return b;
		if (b < 0) return a;
		if (this.values[a] === this.values[b]) return Math.min(a, b);
		return (this.maximum ? this.values[a] > this.values[b] : this.values[a] < this.values[b])
			? a
			: b;
	}
	query(from, to) {
		let left = from + this.size,
			right = to + this.size,
			result = -1;
		while (left <= right) {
			if (left % 2 === 1) result = this.choose(result, this.tree[left++]);
			if (right % 2 === 0) result = this.choose(result, this.tree[right--]);
			left = Math.floor(left / 2);
			right = Math.floor(right / 2);
		}
		return result;
	}
}

/** First strictly higher/lower midpoint to the right, never crossing unavailable data. */
function nextMidpointBreaks(midpoints, runs, higher) {
	const next = new Int32Array(midpoints.length).fill(-1);
	for (const [from, to] of runs) {
		const stack = [];
		for (let i = to; i >= from; i--) {
			while (
				stack.length &&
				(higher ? midpoints[stack.at(-1)] <= midpoints[i] : midpoints[stack.at(-1)] >= midpoints[i])
			)
				stack.pop();
			next[i] = stack.at(-1) ?? to + 1;
			stack.push(i);
		}
	}
	return next;
}

/**
 * Historical hierarchy, not a stream of causal entry signals. A caller replaying history
 * must pass the barCount available at that time instead of reusing the final map.
 */
export function calculateRecursiveVwaps(
	bars,
	{ barCount = bars.length, swingRadius = SWING_RADIUS } = {}
) {
	if (!Number.isInteger(swingRadius) || swingRadius < 1)
		throw new Error('Swing radius must be a positive integer');
	if (!Number.isInteger(barCount) || barCount < 0 || barCount > bars.length)
		throw new Error('Invalid historical bar count');
	const limit = barCount;
	const highs = Array(limit).fill(null),
		lows = Array(limit).fill(null),
		midpoints = Array(limit).fill(null);
	const runs = [];
	let start = null;
	for (let i = 0; i < limit; i++) {
		if (validBar(bars[i])) {
			if (start === null) start = i;
			highs[i] = bars[i].high;
			lows[i] = bars[i].low;
			midpoints[i] = (highs[i] + lows[i]) / 2;
		} else if (start !== null) {
			runs.push([start, i - 1]);
			start = null;
		}
	}
	if (start !== null) runs.push([start, limit - 1]);
	const midLowTree = new ExtremeIndexTree(midpoints, false),
		midHighTree = new ExtremeIndexTree(midpoints, true);
	const higherBreaks = nextMidpointBreaks(midpoints, runs, true),
		lowerBreaks = nextMidpointBreaks(midpoints, runs, false);
	const eligibleHighs = Array(limit).fill(null),
		eligibleLows = Array(limit).fill(null);
	for (const [from, to] of runs) {
		// Boundaries close unfinished edge sections; actual global extremes remain roots even
		// when they do not have two candles on both sides yet.
		for (const i of [from, to, midHighTree.query(from, to)]) eligibleHighs[i] = midpoints[i];
		for (const i of [from, to, midLowTree.query(from, to)]) eligibleLows[i] = midpoints[i];
		for (let i = from + swingRadius; i <= to - swingRadius; i++) {
			if (midHighTree.query(i - swingRadius, i + swingRadius) === i)
				eligibleHighs[i] = midpoints[i];
			if (midLowTree.query(i - swingRadius, i + swingRadius) === i) eligibleLows[i] = midpoints[i];
		}
	}
	const segments = [],
		roots = [];
	for (const side of ['red', 'teal']) {
		const extremumTree = new ExtremeIndexTree(
			side === 'red' ? eligibleHighs : eligibleLows,
			side === 'red'
		);
		const endpointTree = side === 'red' ? midLowTree : midHighTree;
		const breaks = side === 'red' ? higherBreaks : lowerBreaks;
		const byAnchor = new Map();
		for (const [from, to] of runs) {
			const stack = [{ from, to, parent: -1, depth: 0 }];
			while (stack.length) {
				const part = stack.pop();
				if (part.from > part.to) continue;
				const node = extremumTree.query(part.from, part.to);
				if (node < 0) continue;
				if (part.parent < 0) roots.push({ side, index: node, from, to });
				else {
					const anchorIndex = Math.min(node, part.parent),
						boundaryIndex = Math.max(node, part.parent);
					// A smaller intervening swing no longer ends the search. Only a midpoint
					// beyond the anchor invalidates it; otherwise search to the end of this run.
					const searchEndIndex = Math.min(to, breaks[anchorIndex] - 1);
					const endIndex = endpointTree.query(anchorIndex + 1, searchEndIndex);
					if (
						endIndex > anchorIndex &&
						(side === 'red'
							? midpoints[endIndex] < midpoints[anchorIndex]
							: midpoints[endIndex] > midpoints[anchorIndex])
					) {
						const relationship = {
							parentIndex: part.parent,
							childIndex: node,
							boundaryIndex,
							endIndex,
							depth: part.depth - 1
						};
						const existing = byAnchor.get(anchorIndex);
						if (existing) {
							// Same origin means the same VWAP; overlapping recursive branches are drawn once.
							existing.endIndex = Math.max(existing.endIndex, endIndex);
							existing.depth = Math.min(existing.depth, relationship.depth);
							existing.relationships.push(relationship);
						} else
							byAnchor.set(anchorIndex, {
								side,
								anchorIndex,
								endIndex,
								searchEndIndex,
								invalidatedAtIndex: breaks[anchorIndex] <= to ? breaks[anchorIndex] : null,
								depth: relationship.depth,
								relationships: [relationship],
								knownAtIndex: limit - 1
							});
					}
				}
				stack.push({ from: node + 1, to: part.to, parent: node, depth: part.depth + 1 });
				stack.push({ from: part.from, to: node - 1, parent: node, depth: part.depth + 1 });
			}
		}
		segments.push(...byAnchor.values());
	}
	segments.sort((a, b) => a.depth - b.depth || a.anchorIndex - b.anchorIndex);
	const inputs = bars.slice(0, limit).map((bar) => (validBar(bar) ? bar : { ...bar, volume: 0 }));
	return {
		segments,
		roots,
		cumulative: buildCumulativeColoredPrices(inputs),
		barCount: limit,
		swingRadius,
		knownAtIndex: limit - 1,
		builtThroughCandleTime: limit ? bars[limit - 1].time : null,
		historical: true
	};
}
