import { redPriceSource, tealPriceSource } from "./vwapPriceSources.js";
import { isRollingBandReady } from "./rollingBands.js";

export const MIN_VISIBLE_VWAP_CANDLES = 72;

const validBar = (bar) =>
	bar &&
	!bar.isPlaceholder &&
	[bar.open, bar.high, bar.low, bar.close, bar.volume].every(
		(v) => Number.isFinite(v) && v > 0,
	) &&
	bar.high >= Math.max(bar.open, bar.close) &&
	bar.low <= Math.min(bar.open, bar.close);

function readyBands(bar) {
	const bands = bar.rollingBands;
	return isRollingBandReady(bands) &&
		Number.isFinite(bands.vwap) &&
		bands.vwap > 0 &&
		Number.isFinite(bands.upperBand) &&
		Number.isFinite(bands.lowerBand) &&
		bands.lowerBand <= bands.vwap &&
		bands.upperBand >= bands.vwap
		? bands
		: null;
}

function accumulate(accumulator, source, volume) {
	const weight = accumulator.weight + volume;
	accumulator.mean = accumulator.weight
		? accumulator.mean + (source - accumulator.mean) * (volume / weight)
		: source;
	accumulator.weight = weight;
}

/** One anchor per consecutive outer-band excursion; its wick extreme can develop live. */
export function calculateSequentialVwaps(
	bars,
	{ barCount = bars.length, closedBarCount = barCount } = {},
) {
	if (!Number.isInteger(barCount) || barCount < 0 || barCount > bars.length)
		throw new Error("Invalid bar count");
	if (
		!Number.isInteger(closedBarCount) ||
		closedBarCount < 0 ||
		closedBarCount > barCount
	)
		throw new Error("Invalid closed bar count");
	const segments = [],
		markers = [];
	const redVwap = Array(barCount).fill(null),
		tealVwap = Array(barCount).fill(null);
	const states = ["red", "teal"].map((side) => ({
		side,
		segment: null,
		weight: 0,
		mean: null,
		seen: false,
		run: null,
	}));
	let globalHigh = -Infinity,
		globalLow = Infinity;
	for (let index = 0; index < barCount; index++) {
		const bar = bars[index];
		const valid = validBar(bar);
		const bands = valid ? readyBands(bar) : null;
		if (bands) {
			globalHigh = Math.max(globalHigh, bar.high);
			globalLow = Math.min(globalLow, bar.low);
		}
		for (const state of states) {
			const red = state.side === "red";
			const extreme = red ? bar?.high : bar?.low;
			const outside = Boolean(
				bands && (red ? extreme > bands.upperBand : extreme < bands.lowerBand),
			);
			const moreExtreme = (value, reference) =>
				red ? value > reference : value < reference;
			if (!outside && state.run) {
				if (state.run.marker) state.run.marker.confirmationIndex = index;
				state.run = null;
			}
			if (!valid) {
				if (state.segment) {
					state.segment.endReason = "gap";
					state.segment.closedAtIndex = index;
				}
				state.segment = null;
				state.weight = 0;
				state.mean = null;
				continue;
			}
			if (!state.segment && !bands) continue;
			const source = red ? redPriceSource(bar) : tealPriceSource(bar);
			if (!state.segment) {
				state.segment = {
					side: state.side,
					anchorIndex: index,
					endIndex: index,
					endReason: null,
					closedAtIndex: null,
					extremePrice: extreme,
					outside,
				};
				segments.push(state.segment);
				const marker = {
					side: state.side,
					index,
					price: source,
					extremePrice: extreme,
					reason: state.seen ? "gap-reseed" : "seed",
					previousAnchorIndex: null,
					priorVwap: null,
					referenceVwap: null,
					confirmationIndex: outside ? null : index,
				};
				markers.push(marker);
				state.seen = true;
				state.weight = bar.volume;
				state.mean = source;
				if (outside) {
					state.run = {
						extreme,
						previousSegment: null,
						replacement: state.segment,
						marker,
						weight: 0,
						mean: null,
					};
				}
				continue;
			}

			let replaced = false;
			if (outside) {
				state.run ??= {
					extreme: red ? -Infinity : Infinity,
					previousSegment: state.segment,
					replacement: null,
					marker: null,
					weight: state.weight,
					mean: state.mean,
				};
				const run = state.run;
				const priorVwap = run.mean;
				// Continue the pre-excursion VWAP independently of any developing replacement.
				accumulate(run, source, bar.volume);
				if (moreExtreme(extreme, run.extreme)) {
					run.extreme = extreme;
					if (!run.previousSegment || moreExtreme(extreme, run.mean)) {
						if (!run.replacement) {
							run.replacement = {
								side: state.side,
								anchorIndex: index,
								endIndex: index,
								endReason: null,
								closedAtIndex: null,
								extremePrice: extreme,
								outside,
							};
							segments.push(run.replacement);
							run.marker = {
								side: state.side,
								reason: "outer-band",
								previousAnchorIndex: run.previousSegment.anchorIndex,
								confirmationIndex: null,
							};
							markers.push(run.marker);
						}
						state.segment = run.replacement;
						state.segment.anchorIndex = index;
						state.segment.extremePrice = extreme;
						if (run.previousSegment) {
							run.previousSegment.endIndex = index - 1;
							run.previousSegment.closedAtIndex = index;
							run.previousSegment.endReason = "restarted";
						}
						Object.assign(run.marker, {
							index,
							price: source,
							extremePrice: extreme,
							priorVwap: run.previousSegment ? priorVwap : null,
							referenceVwap: run.previousSegment ? run.mean : null,
						});
						state.weight = bar.volume;
						state.mean = source;
						replaced = true;
					}
				}
			}
			if (!replaced) accumulate(state, source, bar.volume);
			state.segment.endIndex = index;
		}
	}
	// Rebuild nonoverlapping lines from retained anchors after each excursion's anchor moves.
	const visibleAnchors = new Set();
	for (const segment of segments) {
		const red = segment.side === "red";
		segment.candleCount = segment.endIndex - segment.anchorIndex + 1;
		const globalExtreme =
			segment.outside &&
			segment.endReason === null &&
			segment.extremePrice === (red ? globalHigh : globalLow);
		segment.visibilityReason =
			segment.candleCount >= MIN_VISIBLE_VWAP_CANDLES
				? "minimum-duration"
				: globalExtreme
					? "active-global-extreme"
					: null;
		segment.visible = segment.visibilityReason !== null;
		if (segment.visible)
			visibleAnchors.add(`${segment.side}:${segment.anchorIndex}`);
		const values = red ? redVwap : tealVwap;
		const accumulator = { weight: 0, mean: null };
		for (let index = segment.anchorIndex; index <= segment.endIndex; index++) {
			const bar = bars[index];
			accumulate(
				accumulator,
				red ? redPriceSource(bar) : tealPriceSource(bar),
				bar.volume,
			);
			values[index] = accumulator.mean;
		}
	}
	for (const marker of markers) {
		marker.visible = visibleAnchors.has(`${marker.side}:${marker.index}`);
		marker.status =
			marker.confirmationIndex !== null &&
			marker.confirmationIndex < closedBarCount
				? "confirmed"
				: "live";
	}
	markers.sort((a, b) => a.index - b.index || a.side.localeCompare(b.side));
	return {
		segments,
		markers,
		redVwap,
		tealVwap,
		barCount,
		closedBarCount,
		active: { red: states[0].segment, teal: states[1].segment },
	};
}
