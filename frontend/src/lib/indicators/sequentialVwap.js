import { redPriceSource, tealPriceSource } from './independentAnchoredVwap.js';
import { isRollingBandReady, ROLLING_BAND_WINDOW } from './rollingBands.js';

export const MIN_VISIBLE_VWAP_CANDLES = 72;
export const VWAP_RECORD_WINDOW = ROLLING_BAND_WINDOW;

const validBar = (bar) =>
	bar &&
	!bar.isPlaceholder &&
	[bar.open, bar.high, bar.low, bar.close, bar.volume].every((v) => Number.isFinite(v) && v > 0) &&
	bar.high >= Math.max(bar.open, bar.close) &&
	bar.low <= Math.min(bar.open, bar.close);

// Use the same per-candle rolling snapshot that draws the gray bands, never calendar bands.
function rollingDispersion(bar) {
	if (!isRollingBandReady(bar.rollingBands)) return null;
	const center = bar.rollingBands?.vwap,
		std = bar.rollingBands?.bandStd;
	if (
		!Number.isFinite(center) ||
		center <= 0 ||
		!Number.isFinite(std) ||
		std <= Number.EPSILON * Math.abs(center) * 16
	)
		return null;
	return std;
}

/** One active VWAP per color. Every candle is processed once against the pre-reset anchor. */
export function calculateSequentialVwaps(
	bars,
	{ barCount = bars.length, closedBarCount = barCount } = {}
) {
	if (!Number.isInteger(barCount) || barCount < 0 || barCount > bars.length)
		throw new Error('Invalid bar count');
	if (!Number.isInteger(closedBarCount) || closedBarCount < 0 || closedBarCount > barCount)
		throw new Error('Invalid closed bar count');
	const segments = [],
		markers = [];
	const redVwap = Array(barCount).fill(null),
		tealVwap = Array(barCount).fill(null);
	const states = ['red', 'teal'].map((side) => ({
		side,
		segment: null,
		weight: 0,
		mean: null,
		seen: false,
		lastTriggerIndex: null,
		marker: null,
		previousSegment: null,
		// Monotone queue of scores as observed against each candle's active, pre-reset line.
		records: []
	}));
	for (let index = 0; index < barCount; index++) {
		const bar = bars[index];
		const std = validBar(bar) ? rollingDispersion(bar) : null;
		for (const state of states) {
			while (state.records.length && state.records[0].index <= index - VWAP_RECORD_WINDOW)
				state.records.shift();
			if (!validBar(bar)) {
				if (state.segment) {
					state.segment.endReason = 'gap';
					state.segment.closedAtIndex = index;
					state.segment = null;
					state.weight = 0;
					state.mean = null;
				}
				state.lastTriggerIndex = null;
				state.previousSegment = null;
				continue;
			}
			if (!state.segment && std === null) continue;
			const red = state.side === 'red';
			const source = red ? redPriceSource(bar) : tealPriceSource(bar);
			const priorVwap = state.mean;
			const combinedWeight = state.weight + bar.volume;
			const currentVwap = state.segment
				? state.mean + (source - state.mean) * (bar.volume / combinedWeight)
				: source;
			const anchorScore = state.segment?.deviationScore ?? null;
			const recordScore = state.records[0]?.score ?? null;
			// Include this candle's volume in the old line, then score it BEFORE any reset.
			// A seed has no old line to compare against and must not establish a score record.
			const openScore = state.segment && std !== null ? (bar.open - currentVwap) / std : null;
			const closeScore = state.segment && std !== null ? (bar.close - currentVwap) / std : null;
			const score =
				Number.isFinite(openScore) && Number.isFinite(closeScore)
					? red
						? Math.max(openScore, closeScore)
						: Math.min(openScore, closeScore)
					: null;
			const exceeds = (value) =>
				red ? value > Math.max(0, recordScore) : value < Math.min(0, recordScore);
			const openBreak = score !== null && exceeds(openScore);
			const closeBreak = score !== null && exceeds(closeScore);
			if (score !== null) {
				while (
					state.records.length &&
					(red ? score >= state.records.at(-1).score : score <= state.records.at(-1).score)
				)
					state.records.pop();
				state.records.push({ index, score });
			}
			const triggered = Boolean(openBreak || closeBreak);
			const replaceRun = triggered && state.lastTriggerIndex === index - 1;
			if (!state.segment || triggered) {
				const previousAnchorIndex = replaceRun
					? state.marker.previousAnchorIndex
					: (state.segment?.anchorIndex ?? null);
				const reason = state.segment ? 'deviation-record' : state.seen ? 'gap-reseed' : 'seed';
				if (replaceRun) {
					// Move the single anchor for this run; the preceding line continues to it.
					state.segment.anchorIndex = index;
					if (state.previousSegment) {
						state.previousSegment.endIndex = index - 1;
						state.previousSegment.closedAtIndex = index;
					}
				} else {
					state.previousSegment = state.segment;
					if (state.segment) {
						// The trigger candle belongs exclusively to the replacement segment.
						state.segment.endReason = 'restarted';
						state.segment.closedAtIndex = index;
					}
					state.segment = {
						side: state.side,
						anchorIndex: index,
						endIndex: index,
						endReason: null,
						closedAtIndex: null
					};
					segments.push(state.segment);
				}
				state.segment.deviationScore = score;
				state.weight = bar.volume;
				state.mean = source;
				state.seen = true;
				const marker = {
					side: state.side,
					index,
					price: source,
					reason,
					previousAnchorIndex,
					trigger: openBreak
						? closeBreak
							? 'open-and-close'
							: 'open'
						: closeBreak
							? 'close'
							: null,
					priorVwap,
					currentVwap,
					anchorScore,
					recordScore,
					deviationScore: score,
					status: index < closedBarCount ? 'confirmed' : 'live'
				};
				if (replaceRun) Object.assign(state.marker, marker);
				else {
					state.marker = marker;
					markers.push(marker);
				}
			} else {
				state.weight = combinedWeight;
				state.mean = currentVwap;
			}
			state.segment.endIndex = index;
			state.lastTriggerIndex = triggered ? index : null;
		}
	}
	// Rebuild from the retained anchors, including the old line extended through discarded starts.
	const visibleAnchors = new Set();
	for (const segment of segments) {
		const red = segment.side === 'red';
		segment.candleCount = segment.endIndex - segment.anchorIndex + 1;
		const rangeExtreme =
			segment.endReason === null &&
			segment.anchorIndex >= barCount - VWAP_RECORD_WINDOW &&
			(red ? segment.deviationScore > 0 : segment.deviationScore < 0) &&
			segment.deviationScore ===
				states.find((state) => state.side === segment.side).records[0]?.score;
		segment.visibilityReason =
			segment.candleCount >= MIN_VISIBLE_VWAP_CANDLES
				? 'minimum-duration'
				: rangeExtreme
					? 'active-range-extreme'
					: null;
		segment.visible = segment.visibilityReason !== null;
		if (segment.visible) visibleAnchors.add(`${segment.side}:${segment.anchorIndex}`);
		const values = red ? redVwap : tealVwap;
		let weight = 0,
			mean = 0;
		for (let index = segment.anchorIndex; index <= segment.endIndex; index++) {
			const bar = bars[index];
			const source = red ? redPriceSource(bar) : tealPriceSource(bar);
			weight += bar.volume;
			mean += (source - mean) * (bar.volume / weight);
			values[index] = mean;
		}
	}
	for (const marker of markers)
		marker.visible = visibleAnchors.has(`${marker.side}:${marker.index}`);
	markers.sort((a, b) => a.index - b.index || a.side.localeCompare(b.side));
	return {
		segments,
		markers,
		redVwap,
		tealVwap,
		barCount,
		closedBarCount,
		active: { red: states[0].segment, teal: states[1].segment }
	};
}
