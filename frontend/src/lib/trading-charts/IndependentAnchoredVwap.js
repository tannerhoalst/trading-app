const SELL_COLOR = '#dc2626';
const BUY_COLOR = '#0d9488';

export const DEFAULT_INDEPENDENT_VWAP_OPTIONS = Object.freeze({
	positiveDistancePct: 0.25,
	negativeDistancePct: -0.25,
	centerVwapEpsilon: 1e-8
});

function isFinitePositive(value) {
	return Number.isFinite(value) && value > 0;
}

function normalizeOptions(options = {}) {
	return {
		positiveDistancePct:
			Number.isFinite(options.positiveDistancePct) && options.positiveDistancePct > 0
				? options.positiveDistancePct
				: DEFAULT_INDEPENDENT_VWAP_OPTIONS.positiveDistancePct,
		negativeDistancePct:
			Number.isFinite(options.negativeDistancePct) && options.negativeDistancePct < 0
				? options.negativeDistancePct
				: DEFAULT_INDEPENDENT_VWAP_OPTIONS.negativeDistancePct,
		centerVwapEpsilon:
			Number.isFinite(options.centerVwapEpsilon) && options.centerVwapEpsilon > 0
				? options.centerVwapEpsilon
				: DEFAULT_INDEPENDENT_VWAP_OPTIONS.centerVwapEpsilon
	};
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

/** Percentage displacement of the closed price from the unchanged center VWAP. */
export function calculateCenterVwapDistancePct(
	close,
	centerVwap,
	epsilon = DEFAULT_INDEPENDENT_VWAP_OPTIONS.centerVwapEpsilon
) {
	const closeValue = Number(close);
	const centerValue = Number(centerVwap);
	if (
		!isFinitePositive(closeValue) ||
		!Number.isFinite(centerValue) ||
		!Number.isFinite(epsilon) ||
		epsilon <= 0 ||
		centerValue <= epsilon
	) {
		return null;
	}
	const distancePct = ((closeValue - centerValue) / centerValue) * 100;
	return Number.isFinite(distancePct) ? distancePct : null;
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

export function updateExtremeCandidate(candidate, side, index, distancePct) {
	if (!candidate) return { side, index, distancePct };
	const isMoreExtreme =
		side === 'red' ? distancePct > candidate.distancePct : distancePct < candidate.distancePct;
	return isMoreExtreme ? { side, index, distancePct } : candidate;
}

function confirmedAnchor(candidate, confirmationIndex) {
	return {
		side: candidate.side,
		index: candidate.index,
		confirmationIndex,
		distancePct: candidate.distancePct
	};
}

/**
 * Detect independent red and teal anchors from percentage distance to the existing center VWAP.
 *
 * Each side owns its candidate and latest confirmed anchor. Confirming one side never mutates the
 * other side, and a same-side confirmation replaces that side's previous anchor.
 */
export function detectIndependentAnchors(bars, options = {}, barCount = bars.length) {
	const config = normalizeOptions(options);
	const limit = Math.max(0, Math.min(barCount, bars.length));
	const distancePct = Array.from({ length: limit }, () => null);
	const confirmations = [];
	let redAnchor = null;
	let tealAnchor = null;
	let redCandidate = null;
	let tealCandidate = null;

	for (let index = 0; index < limit; index++) {
		const bar = bars[index];
		if (!isFinitePositive(Number(bar?.volume)) || !Number.isFinite(Number(bar?.close))) {
			redCandidate = null;
			tealCandidate = null;
			continue;
		}

		const distance = calculateCenterVwapDistancePct(bar.close, bar.vwap, config.centerVwapEpsilon);
		distancePct[index] = distance;
		if (!Number.isFinite(distance)) {
			redCandidate = null;
			tealCandidate = null;
			continue;
		}

		if (distance >= config.positiveDistancePct) {
			redCandidate = updateExtremeCandidate(redCandidate, 'red', index, distance);
		} else if (redCandidate) {
			redAnchor = confirmedAnchor(redCandidate, index);
			confirmations.push(redAnchor);
			redCandidate = null;
		}

		if (distance <= config.negativeDistancePct) {
			tealCandidate = updateExtremeCandidate(tealCandidate, 'teal', index, distance);
		} else if (tealCandidate) {
			tealAnchor = confirmedAnchor(tealCandidate, index);
			confirmations.push(tealAnchor);
			tealCandidate = null;
		}
	}

	return {
		redAnchor,
		tealAnchor,
		redCandidate,
		tealCandidate,
		confirmations,
		distancePct,
		config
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

export function calculateIndependentVwapSignals(bars, options = {}, barCount = bars.length) {
	const detection = detectIndependentAnchors(bars, options, barCount);
	const cumulative = buildCumulativeColoredPrices(bars, barCount);
	const series = buildIndependentVwapSeries(bars, detection, barCount, cumulative);
	return {
		...detection,
		...series,
		cumulative,
		redAnchors: detection.redAnchor ? [detection.redAnchor] : [],
		tealAnchors: detection.tealAnchor ? [detection.tealAnchor] : []
	};
}

export class IndependentAnchoredVwapRenderer {
	constructor(options = {}) {
		this.options = normalizeOptions(options);
		this.cacheKey = null;
		this.signals = null;
	}

	calculate(bars) {
		// The final display candle may still be receiving trades. It can never confirm an anchor.
		const closedCount = Math.max(0, bars.length - 1);
		const first = bars[0];
		const lastClosed = bars[closedCount - 1];
		const cacheKey = [
			closedCount,
			first?.time ?? 0,
			lastClosed?.time ?? 0,
			lastClosed?.close ?? 0,
			lastClosed?.volume ?? 0,
			lastClosed?.vwap ?? 0
		].join(':');
		if (cacheKey !== this.cacheKey) {
			this.cacheKey = cacheKey;
			this.signals = calculateIndependentVwapSignals(bars, this.options, closedCount);
		}
		return this.signals;
	}

	render(ctx, bars, timeScale, priceScale, panel, plotWidth) {
		if (!bars?.length || !timeScale || !priceScale) return;
		const signals = this.calculate(bars);
		if (!signals) return;

		const visible = timeScale.getVisibleData();
		const fromIndex = Math.max(0, (visible?.fromIndex ?? 0) - 1);
		const toIndex = Math.min(bars.length - 1, visible?.toIndex ?? bars.length - 1);

		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, plotWidth, panel.height);
		ctx.clip();

		this.renderSeries(
			ctx,
			signals.redVwap,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			SELL_COLOR
		);
		this.renderSeries(
			ctx,
			signals.tealVwap,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			BUY_COLOR
		);
		this.renderMarkers(
			ctx,
			signals.redAnchors,
			bars,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			SELL_COLOR,
			'red'
		);
		this.renderMarkers(
			ctx,
			signals.tealAnchors,
			bars,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			BUY_COLOR,
			'teal'
		);

		ctx.restore();
	}

	renderSeries(ctx, values, fromIndex, toIndex, timeScale, priceScale, panel, color) {
		ctx.strokeStyle = color;
		ctx.lineWidth = 1.6;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.beginPath();
		let segmentOpen = false;

		for (let index = fromIndex; index <= toIndex; index++) {
			const value = values[index];
			const x = timeScale.indexToX(index);
			if (!Number.isFinite(value) || !Number.isFinite(x)) {
				segmentOpen = false;
				continue;
			}
			const y = panel.y + priceScale.priceToY(value);
			if (segmentOpen) ctx.lineTo(x, y);
			else {
				ctx.moveTo(x, y);
				segmentOpen = true;
			}
		}
		ctx.stroke();
	}

	renderMarkers(ctx, anchors, bars, fromIndex, toIndex, timeScale, priceScale, panel, color, side) {
		for (const anchor of anchors) {
			if (anchor.index < fromIndex || anchor.index > toIndex) continue;
			const bar = bars[anchor.index];
			const x = timeScale.indexToX(anchor.index);
			if (!bar || !Number.isFinite(x)) continue;
			const candleY =
				panel.y + priceScale.priceToY(side === 'red' ? Number(bar.high) : Number(bar.low));
			const y = candleY + (side === 'red' ? -11 : 11);

			ctx.fillStyle = color;
			ctx.shadowColor = color;
			ctx.shadowBlur = 5;
			ctx.beginPath();
			ctx.arc(x, y, 4, 0, Math.PI * 2);
			ctx.fill();
			ctx.shadowBlur = 0;
		}
	}
}
