import { redPriceSource, tealPriceSource } from './independentAnchoredVwap.js';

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
		seen: false
	}));
	for (let index = 0; index < barCount; index++) {
		const bar = bars[index];
		for (const state of states) {
			if (!validBar(bar)) {
				if (state.segment) {
					state.segment.endReason = 'gap';
					state.segment.closedAtIndex = index;
					state.segment = null;
					state.weight = 0;
					state.mean = null;
				}
				continue;
			}
			const red = state.side === 'red';
			const source = red ? redPriceSource(bar) : tealPriceSource(bar);
			const priorVwap = state.mean;
			const combinedWeight = state.weight + bar.volume;
			const currentVwap = state.segment
				? state.mean + (source - state.mean) * (bar.volume / combinedWeight)
				: source;
			const openBreak = state.segment && (red ? bar.open > priorVwap : bar.open < priorVwap);
			const closeBreak = state.segment && (red ? bar.close > currentVwap : bar.close < currentVwap);
			if (!state.segment || openBreak || closeBreak) {
				const previousAnchorIndex = state.segment?.anchorIndex ?? null;
				const reason = state.segment ? 'body-break' : state.seen ? 'gap-reseed' : 'seed';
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
				state.weight = bar.volume;
				state.mean = source;
				state.seen = true;
				markers.push({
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
					status: index < closedBarCount ? 'confirmed' : 'live'
				});
			} else {
				state.weight = combinedWeight;
				state.mean = currentVwap;
			}
			state.segment.endIndex = index;
			(red ? redVwap : tealVwap)[index] = state.mean;
		}
	}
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
