import { CVD_WINDOW_BARS, rollingCvd } from './rollingCvd.js';

export const MICRO_CVD_WINDOW_BARS = 144;
export const MACRO_CVD_WINDOW_BARS = CVD_WINDOW_BARS;
function isFinitePositive(value) {
	return Number.isFinite(value) && value > 0;
}

/** Candle midpoint (HL2), not a bid/ask midpoint or the close. */
function candleMidPrice(bar) {
	const high = Number(bar?.high);
	const low = Number(bar?.low);
	return isFinitePositive(high) && isFinitePositive(low) && high >= low ? (high + low) / 2 : null;
}

/** Red weights the midpoint of the candle's upper half by volume. */
export function redPriceSource(bar) {
	const mid = candleMidPrice(bar);
	return mid === null ? null : (Number(bar.high) + mid) / 2;
}

/** Cyan weights the midpoint of the candle's lower half by volume. */
export function tealPriceSource(bar) {
	const mid = candleMidPrice(bar);
	return mid === null ? null : (mid + Number(bar.low)) / 2;
}

/** Build both colored prefix sums once so retroactive anchors remain constant-time operations. */
export function buildCumulativeColoredPrices(bars, barCount = bars.length) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const volume = new Float64Array(limit + 1);
	const redPriceVolume = new Float64Array(limit + 1);
	const tealPriceVolume = new Float64Array(limit + 1);

	for (let index = 0; index < limit; index++) {
		volume[index + 1] = volume[index];
		redPriceVolume[index + 1] = redPriceVolume[index];
		tealPriceVolume[index + 1] = tealPriceVolume[index];

		const redPrice = redPriceSource(bars[index]);
		const tealPrice = tealPriceSource(bars[index]);
		const weight = Number(bars[index]?.volume);
		if (![redPrice, tealPrice].every(Number.isFinite) || !isFinitePositive(weight)) continue;

		volume[index + 1] += weight;
		redPriceVolume[index + 1] += redPrice * weight;
		tealPriceVolume[index + 1] += tealPrice * weight;
	}

	return { volume, redPriceVolume, tealPriceVolume, length: limit };
}

/** Calculate either colored anchored VWAP from its dedicated prefix sum. */
export function calculateAnchoredVwap(cumulative, side, anchorIndex, endIndex) {
	if (
		!cumulative ||
		(side !== 'red' && side !== 'teal') ||
		!Number.isInteger(anchorIndex) ||
		!Number.isInteger(endIndex) ||
		anchorIndex < 0 ||
		endIndex < anchorIndex ||
		endIndex >= cumulative.length
	) {
		return null;
	}

	const end = endIndex + 1;
	const totalVolume = cumulative.volume[end] - cumulative.volume[anchorIndex];
	if (!isFinitePositive(totalVolume)) return null;

	const prices = side === 'red' ? cumulative.redPriceVolume : cumulative.tealPriceVolume;
	const weightedPrice = prices[end] - prices[anchorIndex];
	const vwap = weightedPrice / totalVolume;
	return Number.isFinite(vwap) ? vwap : null;
}

function validAnchorBar(bar) {
	return [bar?.high, bar?.low, bar?.close, bar?.volume].every((value) =>
		isFinitePositive(Number(value))
	);
}

function completeCvd(bar) {
	return (
		bar?.deltaComplete === true && Number.isFinite(bar.perpDelta) && Number.isFinite(bar.spotDelta)
	);
}

/**
 * Restart at the first strict perp-minus-spot CVD record in each directional run.
 * A genuine pullback rearms that side; equal readings and window expiry cannot.
 * Bands, price swings and calendar resets do not participate in this decision.
 */
export function detectIndependentAnchors(
	bars,
	barCount = bars.length,
	windowBars = MACRO_CVD_WINDOW_BARS
) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const scores = rollingCvd(bars.slice(0, limit), windowBars);
	const redAnchors = [];
	const tealAnchors = [];
	const states = [
		{ side: 'red', anchors: redAnchors, armed: true },
		{ side: 'teal', anchors: tealAnchors, armed: true }
	];
	for (let index = 0; index < limit; index++) {
		const bar = bars[index];
		const validPrice = validAnchorBar(bar);
		const current = scores[index];
		const previous = scores[index - 1];
		const continuous = completeCvd(bar) && completeCvd(bars[index - 1]);
		for (const state of states) {
			const red = state.side === 'red';
			const price = Number(red ? bar.high : bar.low);
			if (state.anchors.length === 0 && validPrice) {
				state.anchors.push({
					side: state.side,
					index,
					extremePrice: price,
					confirmedIndex: index,
					initial: true
				});
			}
			// Unknown flow never triggers or rearms; resume with an observed baseline first.
			if (!continuous) continue;
			const value = current.difference;
			const previousValue = previous.difference;
			const level = red ? current.previousMaxD : current.previousMinD;
			const pullingAway = red ? value < previousValue : value > previousValue;
			if (pullingAway) state.armed = true;
			const freshRecord =
				Number.isFinite(level) &&
				(red ? value > level && value > previousValue : value < level && value < previousValue);
			if (!state.armed || !freshRecord) continue;
			// Consume a run even if price/volume is invalid, rather than invent a later start.
			state.armed = false;
			if (!validPrice) continue;
			const anchor = {
				side: state.side,
				index,
				extremePrice: price,
				confirmedIndex: index,
				initial: false,
				triggerIndex: index,
				trigger: red ? 'cvd-new-high' : 'cvd-new-low',
				triggerCvdScore: current.score,
				triggerCvdDifference: value,
				previousCvdExtreme: level
			};
			if (state.anchors.at(-1)?.index === index) state.anchors.pop();
			state.anchors.push(anchor);
		}
	}
	return {
		redAnchor: redAnchors.at(-1) ?? null,
		tealAnchor: tealAnchors.at(-1) ?? null,
		redAnchors,
		tealAnchors
	};
}

/** Keep each completed VWAP segment and extend the latest anchors through the live candle. */
export function buildIndependentVwapSeries(
	bars,
	anchors,
	barCount = bars.length,
	cumulative = null
) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const prices = cumulative ?? buildCumulativeColoredPrices(bars, limit);
	const redVwap = Array.from({ length: bars.length }, () => null);
	const tealVwap = Array.from({ length: bars.length }, () => null);

	const fill = (history, side, target) => {
		for (let segment = 0; segment < history.length; segment++) {
			const anchor = history[segment];
			const end = Math.min(limit, history[segment + 1]?.index ?? limit);
			for (let index = anchor.index; index < end; index++) {
				if (!validAnchorBar(bars[index])) continue;
				const vwap = calculateAnchoredVwap(prices, side, anchor.index, index);
				if (Number.isFinite(vwap)) target[index] = vwap;
			}
		}
	};

	fill(anchors.redAnchors ?? (anchors.redAnchor ? [anchors.redAnchor] : []), 'red', redVwap);
	fill(anchors.tealAnchors ?? (anchors.tealAnchor ? [anchors.tealAnchor] : []), 'teal', tealVwap);
	return { redVwap, tealVwap };
}

/** One price/flow recovery setup per confirmed CVD anchor, evaluated without future candles. */
export function calculateVwapEntrySetups(bars, signals, closedBarCount, windowBars) {
	const entries = [];
	const liveEntries = [];
	for (const side of ['red', 'teal']) {
		const anchors = signals[`${side}Anchors`];
		const values = signals[`${side}Vwap`];
		let cursor = -1;
		let used = false;
		for (let index = 0; index < bars.length; index++) {
			while (anchors[cursor + 1]?.index <= index) {
				cursor++;
				used = false;
			}
			const anchor = anchors[cursor];
			if (
				!anchor ||
				anchor.initial ||
				used ||
				index <= anchor.index ||
				index - anchor.index >= windowBars
			)
				continue;
			const bar = bars[index];
			const previous = bars[index - 1];
			if (
				!validAnchorBar(bar) ||
				!validAnchorBar(previous) ||
				!completeCvd(bar) ||
				!completeCvd(previous)
			)
				continue;
			const reference = values[index - 1];
			const currentVwap = values[index];
			if (![reference, currentVwap].every(Number.isFinite)) continue;
			const change = bar.perpDelta - bar.spotDelta;
			const buy = side === 'teal';
			// Test a level known before this candle as well as the updated VWAP, so
			// movement of the average alone cannot manufacture a reclaim/rejection.
			const qualifies = buy
				? change > 0 &&
					bar.close > previous.close &&
					bar.close > Math.max(reference, currentVwap) &&
					(previous.close <= reference || bar.low <= reference)
				: change < 0 &&
					bar.close < previous.close &&
					bar.close < Math.min(reference, currentVwap) &&
					(previous.close >= reference || bar.high >= reference);
			if (!qualifies) continue;
			const entry = {
				index,
				anchorIndex: anchor.index,
				side,
				direction: buy ? 'buy' : 'sell',
				vwap: currentVwap,
				referenceVwap: reference,
				cvdChange: change,
				status: index < closedBarCount ? 'confirmed' : 'live'
			};
			if (index < closedBarCount) {
				entries.push(entry);
				used = true;
			} else if (index === bars.length - 1) liveEntries.push(entry);
		}
	}
	entries.sort((a, b) => a.index - b.index);
	return { entries, liveEntries };
}

export function calculateIndependentVwapSignals(
	bars,
	closedBarCount = bars.length,
	windowBars = MACRO_CVD_WINDOW_BARS
) {
	const detection = detectIndependentAnchors(bars, closedBarCount, windowBars);
	const cumulative = buildCumulativeColoredPrices(bars);
	const series = buildIndependentVwapSeries(bars, detection, bars.length, cumulative);
	// Evaluate a separate hypothetical close for the forming candle. This never mutates
	// confirmed history. Its preview can move or disappear on the next market update.
	const livePreviews = [];
	if (closedBarCount === bars.length - 1 && bars.length > 0) {
		const liveIndex = bars.length - 1;
		const live = detectIndependentAnchors(bars, bars.length, windowBars);
		for (const side of ['red', 'teal']) {
			const candidate = live[`${side}Anchor`];
			if (!candidate || candidate.initial || candidate.confirmedIndex !== liveIndex) continue;
			livePreviews.push({
				...candidate,
				status: 'breakout',
				signalIndex: liveIndex,
				values: bars.map((_, index) =>
					index >= candidate.index
						? calculateAnchoredVwap(cumulative, side, candidate.index, index)
						: null
				)
			});
		}
	}
	return {
		...detection,
		...series,
		...calculateVwapEntrySetups(bars, { ...detection, ...series }, closedBarCount, windowBars),
		cumulative,
		livePreviews
	};
}
