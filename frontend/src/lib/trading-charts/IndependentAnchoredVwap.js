const SELL_COLOR = '#dc2626';
const BUY_COLOR = '#0d9488';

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

export class IndependentAnchoredVwapRenderer {
	constructor() {
		this.cacheKey = null;
		this.signals = null;
	}

	calculate(bars) {
		// The final display candle may still be receiving trades. It contributes to the active VWAPs,
		// but cannot establish a new record anchor until it closes.
		const closedCount = Math.max(0, bars.length - 1);
		const first = bars[0];
		const lastClosed = bars[closedCount - 1];
		const lastDisplay = bars[bars.length - 1];
		const cacheKey = [
			closedCount,
			first?.time ?? 0,
			lastClosed?.time ?? 0,
			lastClosed?.high ?? 0,
			lastClosed?.low ?? 0,
			lastClosed?.close ?? 0,
			lastClosed?.volume ?? 0,
			lastDisplay?.time ?? 0,
			lastDisplay?.high ?? 0,
			lastDisplay?.low ?? 0,
			lastDisplay?.close ?? 0,
			lastDisplay?.volume ?? 0
		].join(':');
		if (cacheKey !== this.cacheKey) {
			this.cacheKey = cacheKey;
			this.signals = calculateIndependentVwapSignals(bars, closedCount);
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
