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

function recordAnchor(side, index, close) {
	return { side, index, recordClose: close };
}

/**
 * Detect independent red and teal anchors from session-record closes.
 *
 * Both colors begin at the first valid closed candle. A strictly higher close replaces only the red
 * anchor, while a strictly lower close replaces only the teal anchor.
 */
export function detectIndependentAnchors(bars, barCount = bars.length) {
	const limit = Math.max(0, Math.min(barCount, bars.length));
	let redAnchor = null;
	let tealAnchor = null;
	let highestClose = null;
	let lowestClose = null;

	for (let index = 0; index < limit; index++) {
		const bar = bars[index];
		const close = Number(bar?.close);
		if (!isFinitePositive(Number(bar?.volume)) || !isFinitePositive(close)) continue;

		if (redAnchor === null) {
			redAnchor = recordAnchor('red', index, close);
			tealAnchor = recordAnchor('teal', index, close);
			highestClose = close;
			lowestClose = close;
			continue;
		}

		if (close > highestClose) {
			highestClose = close;
			redAnchor = recordAnchor('red', index, close);
		}
		if (close < lowestClose) {
			lowestClose = close;
			tealAnchor = recordAnchor('teal', index, close);
		}
	}

	return {
		redAnchor,
		tealAnchor,
		highestClose,
		lowestClose
	};
}

/** Build the two concurrently active VWAP series from the latest anchor of each color. */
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

	const fill = (anchor, side, target) => {
		if (!anchor) return;
		for (let index = anchor.index; index < limit; index++) {
			if (!isFinitePositive(Number(bars[index]?.volume))) continue;
			const vwap = calculateAnchoredVwap(prices, side, anchor.index, index);
			if (Number.isFinite(vwap)) target[index] = vwap;
		}
	};

	fill(anchors.redAnchor, 'red', redVwap);
	fill(anchors.tealAnchor, 'teal', tealVwap);
	return { redVwap, tealVwap };
}

export function calculateIndependentVwapSignals(bars, closedBarCount = bars.length) {
	const detection = detectIndependentAnchors(bars, closedBarCount);
	const cumulative = buildCumulativeColoredPrices(bars);
	const series = buildIndependentVwapSeries(bars, detection, bars.length, cumulative);
	return {
		...detection,
		...series,
		cumulative,
		redAnchors: detection.redAnchor ? [detection.redAnchor] : [],
		tealAnchors: detection.tealAnchor ? [detection.tealAnchor] : []
	};
}
