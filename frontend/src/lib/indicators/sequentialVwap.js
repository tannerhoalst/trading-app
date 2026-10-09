import { redPriceSource, tealPriceSource } from './independentAnchoredVwap.js';

export const MIN_VISIBLE_VWAP_CANDLES = 72;

const validBar = (bar) =>
	bar &&
	!bar.isPlaceholder &&
	[bar.open, bar.high, bar.low, bar.close, bar.volume].every((v) => Number.isFinite(v) && v > 0) &&
	bar.high >= Math.max(bar.open, bar.close) &&
	bar.low <= Math.min(bar.open, bar.close);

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
		previousSegment: null
	}));
	let globalHigh = -Infinity,
		globalLow = Infinity;
	for (let index = 0; index < barCount; index++) {
		const bar = bars[index];
		if (validBar(bar)) {
			globalHigh = Math.max(globalHigh, bar.high);
			globalLow = Math.min(globalLow, bar.low);
		}
		for (const state of states) {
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
			const red = state.side === 'red';
			const source = red ? redPriceSource(bar) : tealPriceSource(bar);
			const priorVwap = state.mean;
			const combinedWeight = state.weight + bar.volume;
			const currentVwap = state.segment
				? state.mean + (source - state.mean) * (bar.volume / combinedWeight)
				: source;
			const anchorBar = state.segment ? bars[state.segment.anchorIndex] : null;
			const anchorLimit = anchorBar ? (red ? anchorBar.high : anchorBar.low) : null;
			const openBreak =
				state.segment &&
				(red
					? bar.open > priorVwap && bar.open > anchorLimit
					: bar.open < priorVwap && bar.open < anchorLimit);
			const closeBreak =
				state.segment &&
				(red
					? bar.close > currentVwap && bar.close > anchorLimit
					: bar.close < currentVwap && bar.close < anchorLimit);
			const triggered = Boolean(openBreak || closeBreak);
			const continuingRun = triggered && state.lastTriggerIndex === index - 1;
			const replaceRun =
				continuingRun && (red ? bar.high > anchorBar.high : bar.low < anchorBar.low);
			if (!state.segment || (triggered && (!continuingRun || replaceRun))) {
				const previousAnchorIndex = replaceRun
					? state.marker.previousAnchorIndex
					: (state.segment?.anchorIndex ?? null);
				const reason = state.segment ? 'body-break' : state.seen ? 'gap-reseed' : 'seed';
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
					anchorLimit,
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
		const anchor = bars[segment.anchorIndex];
		const globalExtreme =
			segment.endReason === null && (red ? anchor.high === globalHigh : anchor.low === globalLow);
		segment.visibilityReason =
			segment.candleCount >= MIN_VISIBLE_VWAP_CANDLES
				? 'minimum-duration'
				: globalExtreme
					? 'active-global-extreme'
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
