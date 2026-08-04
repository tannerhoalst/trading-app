const integerFormatter = new Intl.NumberFormat('en-US', {
	maximumFractionDigits: 0,
	useGrouping: true
});

/**
 * Format a finite numeric value as a rounded integer with thousands separators.
 */
export function formatGroupedInteger(value) {
	const numericValue = Number(value);
	if (!Number.isFinite(numericValue)) return '0';
	return integerFormatter.format(Math.round(numericValue));
}
