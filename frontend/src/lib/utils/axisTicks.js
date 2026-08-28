/**
 * Generate rounded ticks strictly inside a numerical range.
 *
 * Exact visible extrema are deliberately excluded: placing an arbitrary high or low beside the
 * nearest rounded tick produces overlapping labels and makes the extremum look like an annotation.
 */
export function generateInteriorTicks(min, max, targetCount = 5) {
	if (!Number.isFinite(min) || !Number.isFinite(max) || targetCount < 2) return [];
	const range = max - min;
	if (range <= 0) return [min];

	const rawStep = range / (targetCount - 1);
	const magnitude = Math.pow(10, Math.floor(Math.log10(rawStep)));
	const normalizedStep = rawStep / magnitude;

	let stepMultiplier;
	if (normalizedStep <= 1) stepMultiplier = 1;
	else if (normalizedStep <= 2) stepMultiplier = 2;
	else if (normalizedStep <= 2.5) stepMultiplier = 2.5;
	else if (normalizedStep <= 5) stepMultiplier = 5;
	else stepMultiplier = 10;

	const step = stepMultiplier * magnitude;
	const first = Math.ceil(min / step) * step;
	const last = Math.floor(max / step) * step;
	const ticks = [];
	const decimalPlaces = Math.min(12, Math.max(0, Math.ceil(-Math.log10(step)) + 2));

	for (let value = first; value <= last + step * 1e-9; value += step) {
		if (value > min && value < max) ticks.push(Number(value.toFixed(decimalPlaces)));
	}

	return ticks.length > 0 ? ticks : [(min + max) / 2];
}

/**
 * Keep only axis-label candidates that fit without colliding with pane edges, another label, or a
 * live-value badge. Candidates are returned from top to bottom.
 */
export function selectSpacedAxisLabels(
	candidates,
	{ top, bottom, edgePadding = 7, minSpacing = 14, blockedRanges = [] }
) {
	if (!Number.isFinite(top) || !Number.isFinite(bottom) || bottom <= top) return [];
	const eligible = candidates
		.filter(({ y }) => Number.isFinite(y) && y >= top + edgePadding && y <= bottom - edgePadding)
		.filter(
			({ y }) =>
				!blockedRanges.some(
					({ min, max }) => Number.isFinite(min) && Number.isFinite(max) && y >= min && y <= max
				)
		)
		.sort((left, right) => left.y - right.y);

	const selected = [];
	for (const candidate of eligible) {
		if (selected.length === 0 || candidate.y - selected.at(-1).y >= minSpacing) {
			selected.push(candidate);
		}
	}
	return selected;
}
