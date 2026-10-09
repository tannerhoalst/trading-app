import { rollingCvd } from './rollingCvd.js';
import { bandSession } from './bandSession.js';

// Inferred confluence threshold, not a documented rule from the reference trader.
export const ANCHOR_CVD_THRESHOLD = 0.5;
// Initial engineering defaults, not optimized trading parameters.
export const ANCHOR_MAX_SETUP_BARS = 12;
export const ANCHOR_REENTRY_SIGMA = 0.1;

function isFinitePositive(value) {
	return Number.isFinite(value) && value > 0;
}

/** Red uses the candle high as its volume-weighted sell-reference source. */
export function redPriceSource(bar) {
	const high = Number(bar?.high);
	return isFinitePositive(high) ? high : null;
}

/** Teal uses the candle low as its volume-weighted buy-reference source. */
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

function validBands(bar) {
	const values = [bar.lowerBand, bar.innerLowerBand, bar.vwap, bar.innerUpperBand, bar.upperBand];
	return values.every((value, i) => isFinitePositive(value) && (i === 0 || value > values[i - 1]));
}

/**
 * Track an excursion, then require a buffered rejection of its original inner band.
 * Outer-band touches qualify alone; inner-band closes require the matching raw CVD regime.
 * The displayed anchor is backdated to the extreme; confirmedIndex records when it became known.
 */
export function detectIndependentAnchors(bars, barCount = bars.length, options = {}) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const scores = rollingCvd(bars.slice(0, limit));
	const redAnchors = [];
	const tealAnchors = [];
	const states = [
		{ side: 'red', anchors: redAnchors, pending: null, armed: true },
		{ side: 'teal', anchors: tealAnchors, pending: null, armed: true }
	];
	let previousSession = null;

	for (let index = 0; index < limit; index++) {
		const bar = bars[index];
		const session = bandSession(bar, options.sessionAnchor);
		const changedSession = previousSession !== null && session !== previousSession;
		previousSession = session;
		if (changedSession || !validAnchorBar(bar) || !validBands(bar)) {
			for (const state of states) {
				state.pending = null;
				state.armed = true;
			}
		}
		if (!validAnchorBar(bar)) continue;

		for (const state of states) {
			const red = state.side === 'red';
			const price = Number(red ? bar.high : bar.low);
			if (state.anchors.length === 0) {
				state.anchors.push({
					side: state.side,
					index,
					extremePrice: price,
					confirmedIndex: index,
					initial: true
				});
			}
			// A session reset itself must not generate an excursion or confirm an old one.
			if (changedSession || !validBands(bar)) continue;
			if (state.pending && index - state.pending.triggerIndex > ANCHOR_MAX_SETUP_BARS)
				state.pending = null;
			const inner = red ? bar.innerUpperBand : bar.innerLowerBand;
			const outer = red ? bar.upperBand : bar.lowerBand;
			const close = Number(bar.close);
			const score = bar.deltaComplete === true ? scores[index].score : null;
			const outerTouch = red ? price >= outer : price <= outer;
			const innerExtension = red ? close >= inner : close <= inner;
			const matchingCvd =
				Number.isFinite(score) &&
				(red ? score >= ANCHOR_CVD_THRESHOLD : score <= -ANCHOR_CVD_THRESHOLD);
			// Repeated wicks in one excursion must not print repeated entry-like markers.
			// Require a subsequent candle entirely back inside this side's inner band to rearm.
			if (!state.pending && (red ? price < inner : price > inner)) state.armed = true;

			if (!state.pending && state.armed && (outerTouch || (innerExtension && matchingCvd))) {
				state.armed = false;
				state.pending = {
					side: state.side,
					index,
					extremePrice: price,
					initial: false,
					triggerIndex: index,
					trigger: outerTouch ? 'outer-band' : 'inner-band-cvd',
					triggerCvdScore: score,
					// Freeze the boundary: expanding bands alone cannot confirm a rejection.
					reentryLevel:
						inner + (red ? -1 : 1) * ANCHOR_REENTRY_SIGMA * ((bar.upperBand - bar.lowerBand) / 5)
				};
			}
			const pending = state.pending;
			if (!pending) continue;
			// Keep the most recent equal extreme, so a flat top/bottom cannot confirm early.
			if (red ? price >= pending.extremePrice : price <= pending.extremePrice) {
				pending.index = index;
				pending.extremePrice = price;
			}
			const returnedInside = red ? close < pending.reentryLevel : close > pending.reentryLevel;
			// A rejection wick can develop and confirm in one candle. Require a close in
			// the rejection half of its range; a candle cannot qualify both directions this way.
			const midpoint = (Number(bar.high) + Number(bar.low)) / 2;
			const rejectionWick = red ? close < midpoint : close > midpoint;
			if (returnedInside && (index > pending.index || rejectionWick)) {
				const anchor = { ...pending, confirmedIndex: index };
				// A first-candle excursion upgrades the initial seed rather than duplicating it.
				if (state.anchors.at(-1).index === anchor.index) state.anchors.pop();
				state.anchors.push(anchor);
				state.pending = null;
			}
		}
	}

	return {
		redAnchor: redAnchors.at(-1) ?? null,
		tealAnchor: tealAnchors.at(-1) ?? null,
		redAnchors,
		tealAnchors,
		pendingAnchors: states.flatMap((state) => (state.pending ? [{ ...state.pending }] : []))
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

export function calculateIndependentVwapSignals(bars, closedBarCount = bars.length, options = {}) {
	const detection = detectIndependentAnchors(bars, closedBarCount, options);
	const cumulative = buildCumulativeColoredPrices(bars);
	const series = buildIndependentVwapSeries(bars, detection, bars.length, cumulative);
	// Evaluate a separate hypothetical close for the forming candle. This never mutates
	// confirmed history. Its preview can move or disappear on the next market update.
	const livePreviews = [];
	if (closedBarCount === bars.length - 1 && bars.length > 0) {
		const liveIndex = bars.length - 1;
		const live = detectIndependentAnchors(bars, bars.length, options);
		for (const side of ['red', 'teal']) {
			const confirmed = live[`${side}Anchor`];
			const rejected = !confirmed?.initial && confirmed?.confirmedIndex === liveIndex;
			const candidate = rejected
				? confirmed
				: live.pendingAnchors.find((anchor) => anchor.side === side);
			if (!candidate) continue;
			livePreviews.push({
				...candidate,
				status: rejected ? 'rejection' : 'watch',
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
