/** Missing samples and contributor changes must not look like spread moves. */
export function continuousPremium(previous, current) {
	return (
		previous &&
		current &&
		current.index === previous.index + 1 &&
		previous.venues === current.venues &&
		!current.coverageChanged &&
		(current.time === undefined ||
			previous.time === undefined ||
			current.time === previous.time + current.interval)
	);
}

/** Merge minute means by their observation counts, including the forming minute. */
export function mergePremiumAverage(target, candle) {
	const count =
		Number.isFinite(candle.premiumIndex) &&
		Number.isSafeInteger(candle.premiumSamples) &&
		candle.premiumSamples > 0
			? candle.premiumSamples
			: 0;
	const previous = target.premiumSamples ?? 0;
	const venues = count ? (candle.premiumVenues ?? 0) : 0;
	target.premiumCoverageChanged ||=
		candle.premiumCoverageChanged === true ||
		(target.premiumSamples !== undefined && target.premiumVenues !== venues);
	const sum = (target.premiumIndex ?? 0) * previous + (count ? candle.premiumIndex * count : 0);
	target.premiumSamples = previous + count;
	target.premiumIndex = target.premiumSamples ? sum / target.premiumSamples : null;
	target.premiumVenues = (target.premiumVenues ?? 0) | venues;
	if (count) target.premiumComponents = candle.premiumComponents ?? [];
	else target.premiumComponents ??= [];
}
