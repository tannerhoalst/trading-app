import { CVD_BACKGROUND_STYLE, indicatorColorWithOpacity } from '../shared/indicatorPalette.js';

/** Keep ordinary deviations quiet; approach 50% opacity without a hard z-score cap. */
export function imbalanceOpacity(score) {
	if (!Number.isFinite(score)) return 0;
	const strength = Math.max(0, Math.abs(score) - 1);
	return CVD_BACKGROUND_STYLE.maxOpacity * (strength / (1 + strength));
}

export function imbalanceColor(score) {
	const opacity = imbalanceOpacity(score);
	if (opacity === 0) return 'rgba(0, 0, 0, 0)';
	return indicatorColorWithOpacity(
		score > 0 ? CVD_BACKGROUND_STYLE.positiveColor : CVD_BACKGROUND_STYLE.negativeColor,
		opacity
	);
}
