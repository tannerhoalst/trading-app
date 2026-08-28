export function formatBasisPoints(value) {
	if (!Number.isFinite(value)) return '—';
	const sign = value > 0 ? '+' : '';
	return `${sign}${value.toFixed(1)} bp`;
}

export function basisPointsToPercent(value) {
	if (value === null || value === undefined || value === '') return null;
	const basisPoints = Number(value);
	return Number.isFinite(basisPoints) ? basisPoints / 100 : null;
}

// A same-asset BTC perpetual/spot dislocation beyond 20% indicates a bad symbol or unit feed.
export const MAX_ABSOLUTE_PREMIUM_BASIS_POINTS = 2_000;

export function validatedPremiumBasisPoints(basisPoints, perpPrice, spotPrice) {
	const basis = Number(basisPoints);
	const perpetual = Number(perpPrice);
	const spot = Number(spotPrice);
	if (
		!Number.isFinite(basis) ||
		!Number.isFinite(perpetual) ||
		!Number.isFinite(spot) ||
		perpetual <= 0 ||
		spot <= 0 ||
		Math.abs(basis) > MAX_ABSOLUTE_PREMIUM_BASIS_POINTS
	) {
		return null;
	}
	const calculated = (perpetual / spot - 1) * 10_000;
	return Math.abs(calculated - basis) <= 1 ? basis : null;
}

/** Format a percentage-point value, where 0.25 represents 0.25%. */
export function formatPremiumPercent(value) {
	if (!Number.isFinite(value)) return '—';
	const sign = value > 0 ? '+' : '';
	const decimals = Math.abs(value) >= 1 ? 2 : 3;
	return `${sign}${value.toFixed(decimals)}%`;
}
