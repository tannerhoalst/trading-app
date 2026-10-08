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

/**
 * Confirm a loaded-history record wick after two subsequent closed candles turn away from it.
 * The anchor is drawn back at the extreme, but only becomes known at confirmedIndex.
 * Initial seeds provide lines before any swing confirms; they are not swing signals.
 */
export function detectIndependentAnchors(bars, barCount = bars.length) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	let redAnchor = null;
	let tealAnchor = null;
	const redAnchors = [];
	const tealAnchors = [];
	let highestHigh = null;
	let lowestLow = null;
	let pendingRed = null;
	let pendingTeal = null;

	for (let index = 0; index < limit; index++) {
		const bar = bars[index];
		if (!validAnchorBar(bar)) {
			pendingRed = null;
			pendingTeal = null;
			continue;
		}
		const high = Number(bar.high);
		const low = Number(bar.low);

		if (redAnchor === null) {
			redAnchor = { side: 'red', index, recordPrice: high, confirmedIndex: index, initial: true };
			tealAnchor = { side: 'teal', index, recordPrice: low, confirmedIndex: index, initial: true };
			redAnchors.push(redAnchor);
			tealAnchors.push(tealAnchor);
			highestHigh = high;
			lowestLow = low;
			continue;
		}

		if (high > highestHigh) {
			highestHigh = high;
			pendingRed = { side: 'red', index, recordPrice: high };
		} else if (pendingRed) {
			if (high >= pendingRed.recordPrice) pendingRed = null;
			else if (index - pendingRed.index === 2) {
				redAnchor = { ...pendingRed, confirmedIndex: index, initial: false };
				redAnchors.push(redAnchor);
				pendingRed = null;
			}
		}
		if (low < lowestLow) {
			lowestLow = low;
			pendingTeal = { side: 'teal', index, recordPrice: low };
		} else if (pendingTeal) {
			if (low <= pendingTeal.recordPrice) pendingTeal = null;
			else if (index - pendingTeal.index === 2) {
				tealAnchor = { ...pendingTeal, confirmedIndex: index, initial: false };
				tealAnchors.push(tealAnchor);
				pendingTeal = null;
			}
		}
	}

	return {
		redAnchor,
		tealAnchor,
		redAnchors,
		tealAnchors,
		highestHigh,
		lowestLow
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
	return {
		...detection,
		...series,
		cumulative
	};
}
