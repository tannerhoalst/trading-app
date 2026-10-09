import { rollingCvd } from './rollingCvd.js';
function isFinitePositive(value) {
	return Number.isFinite(value) && value > 0;
}

/** Red uses the candle high as its volume-weighted upper reference. */
export function redPriceSource(bar) {
	const high = Number(bar?.high);
	return isFinitePositive(high) ? high : null;
}

/** Cyan uses the candle low as its volume-weighted lower reference. */
export function tealPriceSource(bar) {
	const low = Number(bar?.low);
	return isFinitePositive(low) ? low : null;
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
export function detectIndependentAnchors(bars, barCount = bars.length) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const scores = rollingCvd(bars.slice(0, limit));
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

export function calculateIndependentVwapSignals(bars, closedBarCount = bars.length) {
	const detection = detectIndependentAnchors(bars, closedBarCount);
	const cumulative = buildCumulativeColoredPrices(bars);
	const series = buildIndependentVwapSeries(bars, detection, bars.length, cumulative);
	// Evaluate a separate hypothetical close for the forming candle. This never mutates
	// confirmed history. Its preview can move or disappear on the next market update.
	const livePreviews = [];
	if (closedBarCount === bars.length - 1 && bars.length > 0) {
		const liveIndex = bars.length - 1;
		const live = detectIndependentAnchors(bars, bars.length);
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
		cumulative,
		livePreviews
	};
}
