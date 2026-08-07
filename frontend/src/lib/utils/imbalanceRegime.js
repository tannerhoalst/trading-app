export const IMBALANCE_REGIME_DEFAULTS = Object.freeze({
	neutralThreshold: 0.6,
	exponent: 2,
	maximumOpacity: 0.78
});

/**
 * Convert the backend's signed [-1, 1] imbalance into an extreme-only display strength.
 * Values inside the neutral zone are fully transparent. Values outside it are re-based to [0, 1]
 * and squared, so only observations close to the weekly extreme become visually dominant.
 */
export function calculateImbalanceRegimeStrength(
	relativeImbalance,
	options = IMBALANCE_REGIME_DEFAULTS
) {
	if (relativeImbalance === null || relativeImbalance === undefined) return 0;
	const value = Number(relativeImbalance);
	if (!Number.isFinite(value)) return 0;

	const threshold = Number.isFinite(options.neutralThreshold)
		? Math.max(0, Math.min(0.99, options.neutralThreshold))
		: IMBALANCE_REGIME_DEFAULTS.neutralThreshold;
	const exponent =
		Number.isFinite(options.exponent) && options.exponent > 0
			? options.exponent
			: IMBALANCE_REGIME_DEFAULTS.exponent;
	const magnitude = Math.min(1, Math.abs(value));
	const tailPosition = Math.max(0, (magnitude - threshold) / (1 - threshold));
	return Math.pow(tailPosition, exponent);
}

/** Return the transparent, red, or teal fill used by the imbalance regime pane. */
export function getImbalanceRegimeFill(relativeImbalance, rawImbalance, options = {}) {
	const strength = calculateImbalanceRegimeStrength(relativeImbalance, options);
	const maximumOpacity = Number.isFinite(options.maximumOpacity)
		? Math.max(0, Math.min(1, options.maximumOpacity))
		: IMBALANCE_REGIME_DEFAULTS.maximumOpacity;
	const opacity = strength * maximumOpacity;

	if (opacity <= 0) {
		return { direction: 'neutral', strength: 0, opacity: 0, fillStyle: null };
	}

	const rawValue = Number(rawImbalance);
	const relativeValue = Number(relativeImbalance);
	const directionValue = Number.isFinite(rawValue) && rawValue !== 0 ? rawValue : relativeValue;
	const isPerpDominant = directionValue >= 0;
	const channels = isPerpDominant ? '220, 38, 38' : '13, 148, 136';

	return {
		direction: isPerpDominant ? 'perp-dominant' : 'spot-dominant',
		strength,
		opacity,
		fillStyle: `rgba(${channels}, ${opacity.toFixed(4)})`
	};
}
