const DEFAULT_OPTIONS = Object.freeze({
	lookbackMs: 15 * 60_000,
	baselineMs: 5 * 24 * 60 * 60_000,
	minimumSamples: 20,
	priceFloor: 0.0008,
	priceFull: 0.0035,
	oiFloor: 0.0001,
	oiFull: 0.0012,
	liquidationFloor: 0.0005,
	liquidationFull: 0.02
});

function clamp01(value) {
	return Math.max(0, Math.min(1, value));
}

function smoothstep(edge0, edge1, value) {
	if (!(edge1 > edge0)) return value >= edge1 ? 1 : 0;
	const x = clamp01((value - edge0) / (edge1 - edge0));
	return x * x * (3 - 2 * x);
}

function lowerBound(values, target) {
	let low = 0;
	let high = values.length;
	while (low < high) {
		const middle = (low + high) >>> 1;
		if (values[middle] < target) low = middle + 1;
		else high = middle;
	}
	return low;
}

function upperBound(values, target) {
	let low = 0;
	let high = values.length;
	while (low < high) {
		const middle = (low + high) >>> 1;
		if (values[middle] <= target) low = middle + 1;
		else high = middle;
	}
	return low;
}

class CausalPercentileWindow {
	constructor(windowMs, minimumSamples) {
		this.windowMs = windowMs;
		this.minimumSamples = minimumSamples;
		this.queue = [];
		this.queueStart = 0;
		this.sorted = [];
	}

	removeExpired(time) {
		const cutoff = time - this.windowMs;
		while (this.queueStart < this.queue.length && this.queue[this.queueStart].time < cutoff) {
			const expired = this.queue[this.queueStart++];
			const index = lowerBound(this.sorted, expired.value);
			if (index < this.sorted.length) this.sorted.splice(index, 1);
		}
		if (this.queueStart > 2048 && this.queueStart * 2 > this.queue.length) {
			this.queue = this.queue.slice(this.queueStart);
			this.queueStart = 0;
		}
	}

	rank(time, value) {
		this.removeExpired(time);
		if (this.sorted.length < this.minimumSamples) return null;
		const below = lowerBound(this.sorted, value);
		const atOrBelow = upperBound(this.sorted, value);
		return (below + (atOrBelow - below) * 0.5) / this.sorted.length;
	}

	push(time, value) {
		if (!Number.isFinite(value)) return;
		this.removeExpired(time);
		this.queue.push({ time, value });
		this.sorted.splice(upperBound(this.sorted, value), 0, value);
	}
}

function finitePositive(value) {
	const number = Number(value);
	return Number.isFinite(number) && number > 0 ? number : null;
}

function finiteOrNull(value) {
	if (value === null || value === undefined || value === '') return null;
	const number = Number(value);
	return Number.isFinite(number) ? number : null;
}

function cumulativeIncrement(current, previous) {
	if (!Number.isFinite(current) || !Number.isFinite(previous)) return null;
	return current >= previous ? current - previous : Math.max(0, current);
}

function percentileGate(rank, threshold = 0.65) {
	if (!Number.isFinite(rank)) return 0;
	return smoothstep(threshold, 1, rank);
}

/**
 * Build a causal, signed leverage-exhaustion spectrum from chart bars.
 *
 * Negative values are potential bullish exhaustion after a decline; positive values are
 * potential bearish exhaustion after an advance. OI contraction and price displacement form the
 * base signal. Direction-matched forced liquidations raise confidence when that event history is
 * available, but missing liquidation history never masquerades as a real zero.
 */
export function calculateLeverageExhaustion(bars, options = {}) {
	const settings = { ...DEFAULT_OPTIONS, ...options };
	const results = new Array(bars?.length || 0).fill(null);
	if (!Array.isArray(bars) || bars.length < 2) return results;

	const priceDistribution = new CausalPercentileWindow(
		settings.baselineMs,
		settings.minimumSamples
	);
	const oiDistribution = new CausalPercentileWindow(settings.baselineMs, settings.minimumSamples);
	const liquidationDistribution = new CausalPercentileWindow(
		settings.baselineMs,
		settings.minimumSamples
	);
	const volumePrefix = new Array(bars.length + 1).fill(0);
	const buyEventPrefix = new Array(bars.length + 1).fill(0);
	const sellEventPrefix = new Array(bars.length + 1).fill(0);
	const effectiveOi = new Array(bars.length).fill(null);
	let lastOi = null;
	let referenceIndex = 0;
	let priorBaseMagnitude = 0;
	let priorDirection = 0;

	for (let index = 0; index < bars.length; index++) {
		const bar = bars[index];
		const time = Number(bar?.time);
		const volume = Math.max(0, Number(bar?.volume) || 0);
		volumePrefix[index + 1] = volumePrefix[index] + volume;
		buyEventPrefix[index + 1] =
			buyEventPrefix[index] + Math.max(0, finiteOrNull(bar?.buyLiquidationEvent) ?? 0);
		sellEventPrefix[index + 1] =
			sellEventPrefix[index] + Math.max(0, finiteOrNull(bar?.sellLiquidationEvent) ?? 0);

		const observedOi = finitePositive(bar?.openInterest);
		if (observedOi !== null) lastOi = observedOi;
		effectiveOi[index] = lastOi;

		if (!Number.isFinite(time)) continue;
		const targetTime = time - settings.lookbackMs;
		while (referenceIndex + 1 < index && Number(bars[referenceIndex + 1]?.time) <= targetTime) {
			referenceIndex++;
		}
		if (referenceIndex >= index || Number(bars[referenceIndex]?.time) > targetTime) continue;

		const reference = bars[referenceIndex];
		const close = finitePositive(bar?.close);
		const referenceClose = finitePositive(reference?.close);
		const oi = effectiveOi[index];
		const referenceOi = effectiveOi[referenceIndex];
		if (close === null || referenceClose === null || oi === null || referenceOi === null) continue;

		const priceReturn = Math.log(close / referenceClose);
		const oiChange = Math.log(oi / referenceOi);
		const priceMove = Math.abs(priceReturn);
		const oiDrop = Math.max(0, -oiChange);
		const direction = Math.sign(priceReturn);
		const priceRank = priceDistribution.rank(time, priceMove);
		const oiRank = oiDistribution.rank(time, oiDrop);

		const buyIncrement = cumulativeIncrement(
			finiteOrNull(bar?.buyLiquidations),
			finiteOrNull(reference?.buyLiquidations)
		);
		const sellIncrement = cumulativeIncrement(
			finiteOrNull(bar?.sellLiquidations),
			finiteOrNull(reference?.sellLiquidations)
		);
		const directBuyEvents = buyEventPrefix[index + 1] - buyEventPrefix[referenceIndex + 1];
		const directSellEvents = sellEventPrefix[index + 1] - sellEventPrefix[referenceIndex + 1];
		const windowVolume = Math.max(1, volumePrefix[index + 1] - volumePrefix[referenceIndex + 1]);
		const matchedLiquidations =
			direction > 0
				? directBuyEvents > 0
					? directBuyEvents
					: buyIncrement
				: direction < 0
					? directSellEvents > 0
						? directSellEvents
						: sellIncrement
					: null;
		const liquidationRatio =
			matchedLiquidations === null ? null : Math.max(0, matchedLiquidations) / windowVolume;
		const liquidationRank =
			liquidationRatio === null ? null : liquidationDistribution.rank(time, liquidationRatio);

		if (priceRank !== null && oiRank !== null && direction !== 0 && oiDrop > 0) {
			const priceEvidence =
				percentileGate(priceRank) * smoothstep(settings.priceFloor, settings.priceFull, priceMove);
			const oiEvidence =
				percentileGate(oiRank) * smoothstep(settings.oiFloor, settings.oiFull, oiDrop);
			const baseMagnitude = Math.sqrt(priceEvidence * oiEvidence);
			const liquidationEvidence =
				liquidationRatio === null
					? 0
					: Math.max(
							percentileGate(liquidationRank, 0.7),
							smoothstep(settings.liquidationFloor, settings.liquidationFull, liquidationRatio)
						);

			// Event history is sparse and unavailable before local observation. A real, unusually
			// large direction-matched liquidation can lift confidence to 1; OI-only evidence caps
			// the signal at 0.72 so maximum saturation remains reserved for confirmed forced flow.
			const liquidationConfirmation =
				liquidationRatio === null
					? 0.72
					: liquidationRatio > 0
						? 0.72 + 0.28 * liquidationEvidence
						: 0.62;
			const fading =
				direction === priorDirection && priorBaseMagnitude > baseMagnitude && priorBaseMagnitude > 0
					? clamp01((priorBaseMagnitude - baseMagnitude) / (priorBaseMagnitude * 0.5))
					: 0;
			const turnConfirmation = 0.82 + 0.18 * fading;
			const magnitude = clamp01(baseMagnitude * liquidationConfirmation * turnConfirmation);

			results[index] = {
				score: direction * magnitude,
				priceReturn,
				oiChange,
				liquidationRatio,
				liquidationConfirmed:
					liquidationRatio !== null && liquidationRatio > 0 && liquidationEvidence >= 0.5,
				fading: fading > 0,
				priceRank,
				oiRank
			};

			priorBaseMagnitude = baseMagnitude;
			priorDirection = direction;
		} else {
			priorBaseMagnitude = 0;
			priorDirection = direction;
		}

		priceDistribution.push(time, priceMove);
		oiDistribution.push(time, oiDrop);
		if (liquidationRatio !== null) liquidationDistribution.push(time, liquidationRatio);
	}

	return results;
}

export { DEFAULT_OPTIONS as LEVERAGE_EXHAUSTION_DEFAULTS };
