export function formatBasisPoints(value) {
	if (!Number.isFinite(value)) return '—';
	const sign = value > 0 ? '+' : '';
	return `${sign}${value.toFixed(1)} bp`;
}
