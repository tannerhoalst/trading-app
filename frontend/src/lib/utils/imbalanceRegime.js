export const IMBALANCE_REGIME_DEFAULTS = Object.freeze({
	exponent: 2,
	maximumOpacity: 0.78
});

/**
 * Convert the backend's signed [-1, 1] continuous reversal confidence into display strength.
 * The square keeps partial evidence subtle while preserving high-confidence regions.
 */
export function calculateImbalanceRegimeStrength(
	relativeImbalance,
	options = IMBALANCE_REGIME_DEFAULTS
) {
	if (relativeImbalance === null || relativeImbalance === undefined) return 0;
	const value = Number(relativeImbalance);
	if (!Number.isFinite(value)) return 0;
	const exponent =
		Number.isFinite(options.exponent) && options.exponent > 0
			? options.exponent
			: IMBALANCE_REGIME_DEFAULTS.exponent;

	return Math.pow(Math.min(1, Math.abs(value)), exponent);
}

/** Return the transparent, red, or blue fill used by the imbalance regime pane. */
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
	const directionValue =
		Number.isFinite(relativeValue) && relativeValue !== 0 ? relativeValue : rawValue;
	const isPerpDominant = directionValue >= 0;
	const channels = isPerpDominant ? '220, 38, 38' : '37, 99, 235';

	return {
		direction: isPerpDominant ? 'perp-dominant' : 'spot-dominant',
		strength,
		opacity,
		fillStyle: `rgba(${channels}, ${opacity.toFixed(4)})`
	};
}
