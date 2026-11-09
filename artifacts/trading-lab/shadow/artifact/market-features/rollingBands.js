const VWAP_BAND_MULTIPLIER = 2.5;

export const ROLLING_BAND_WINDOW = 1440;
const empty = () => ({
	weight: 0,
	mean: 0,
	m2: 0,
	partialCount: 0,
	sampleCount: 0,
});

// Anchor records must never compete with scores calculated from a startup-sized window.
export function isRollingBandReady(bands) {
	return (
		bands?.windowCount >= ROLLING_BAND_WINDOW &&
		bands?.sampleCount >= ROLLING_BAND_WINDOW &&
		bands?.partial === false
	);
}

// Merge weighted Welford summaries without subtracting nearly equal price-squared sums.
function merge(left, right) {
	const weight = left.weight + right.weight;
	const partialCount = left.partialCount + right.partialCount;
	const sampleCount = left.sampleCount + right.sampleCount;
	if (!left.weight) return { ...right, partialCount, sampleCount };
	if (!right.weight) return { ...left, partialCount, sampleCount };
	const delta = right.mean - left.mean;
	return {
		weight,
		mean: left.mean + delta * (right.weight / weight),
		m2:
			left.m2 +
			right.m2 +
			delta * delta * left.weight * (right.weight / weight),
		partialCount,
		sampleCount,
	};
}

/** Fixed candle-count window. A ring plus summary tree supports stable live replacements. */
export class RollingBands {
	constructor(windowSize = ROLLING_BAND_WINDOW) {
		if (!Number.isInteger(windowSize) || windowSize < 1)
			throw new Error("Invalid rolling band window");
		this.windowSize = windowSize;
		this.leafCount = 2 ** Math.ceil(Math.log2(windowSize));
		this.tree = Array.from({ length: 2 * this.leafCount }, empty);
		this.cursor = -1;
		this.count = 0;
		this.lastTime = -Infinity;
		this.values = new Map();
	}

	update(bar) {
		if (bar.time < this.lastTime)
			throw new Error("Older band inputs require rebuilding rolling bands");
		if (bar.time !== this.lastTime) {
			this.cursor = (this.cursor + 1) % this.windowSize;
			this.count = Math.min(this.windowSize, this.count + 1);
		}
		const valid =
			[bar.high, bar.low, bar.close].every(
				(v) => Number.isFinite(v) && v > 0,
			) &&
			bar.high >= Math.max(bar.low, bar.close) &&
			bar.low <= bar.close &&
			Number.isFinite(bar.volume) &&
			bar.volume >= 0;
		let node = this.leafCount + this.cursor;
		this.tree[node] = {
			weight: valid ? bar.volume : 0,
			mean: valid && bar.volume > 0 ? (bar.high + bar.low + bar.close) / 3 : 0,
			m2: 0,
			partialCount: !valid || bar.bandInputPartial === true ? 1 : 0,
			sampleCount: valid && bar.volume > 0 ? 1 : 0,
		};
		while (node > 1) {
			node = Math.floor(node / 2);
			this.tree[node] = merge(this.tree[node * 2], this.tree[node * 2 + 1]);
		}
		const state = this.tree[1];
		const vwap = valid && state.weight > 0 ? state.mean : null;
		const bandStd =
			vwap === null ? null : Math.sqrt(Math.max(0, state.m2 / state.weight));
		const span = bandStd === null ? null : bandStd * VWAP_BAND_MULTIPLIER;
		const result = {
			vwap,
			bandStd,
			upperBand: vwap === null ? null : vwap + span,
			lowerBand: vwap === null ? null : vwap - span,
			innerUpperBand: vwap === null ? null : vwap + span / 2,
			innerLowerBand: vwap === null ? null : vwap - span / 2,
			windowCount: this.count,
			sampleCount: state.sampleCount,
			partial: this.count < this.windowSize || state.partialCount > 0,
		};
		this.lastTime = bar.time;
		this.values.set(bar.time, result);
		return result;
	}
}
