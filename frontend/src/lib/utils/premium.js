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

/** Format a percentage-point value, where 0.25 represents 0.25%. */
export function formatPremiumPercent(value) {
	if (!Number.isFinite(value)) return '—';
	const sign = value > 0 ? '+' : '';
	const decimals = Math.abs(value) >= 1 ? 2 : 3;
	return `${sign}${value.toFixed(decimals)}%`;
}
