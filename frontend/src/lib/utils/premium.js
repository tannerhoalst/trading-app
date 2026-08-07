/** Normalize signed basis points onto a robust zero-centered [-1, 1] scale. */
export function normalizePremiumBasis(basisPoints, scaleBps) {
	if (basisPoints === null || basisPoints === undefined) return null;
	const value = Number(basisPoints);
	const scale = Number(scaleBps);
	if (!Number.isFinite(value) || !Number.isFinite(scale) || scale <= 0) return null;
	return Math.max(-1, Math.min(1, value / scale));
}

/**
 * Calculate the absolute-value percentile used to scale the oscillator.
 * A floor prevents quiet regimes from magnifying economically insignificant noise.
 */
export function robustPremiumScale(values, percentile = 95, minimumScaleBps = 1) {
	const absolute = values
		.map(Number)
		.filter(Number.isFinite)
		.map(Math.abs)
		.sort((left, right) => left - right);
	if (absolute.length === 0) return minimumScaleBps;
	const rank = Math.max(
		0,
		Math.min(absolute.length - 1, Math.ceil((percentile / 100) * absolute.length) - 1)
	);
	return Math.max(minimumScaleBps, absolute[rank]);
}

export function formatBasisPoints(value) {
	if (!Number.isFinite(value)) return '—';
	const sign = value > 0 ? '+' : '';
	return `${sign}${value.toFixed(1)} bp`;
}
