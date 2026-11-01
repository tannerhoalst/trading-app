import { PREMIUM_FILL_STYLE, indicatorColorWithOpacity } from '../../shared/indicatorPalette.js';
import { continuousPremium } from '../../indicators/premium.js';

/** Fill only the area between each continuous premium trace and its zero baseline. */
export function renderPremiumArea(ctx, indicator, x, y, width, height, bars) {
	if (bars.length < 2 || width <= 0 || height <= 0) return;
	const zeroY = indicator.percentToPaneY(0, y, height);
	const sides = [
		{ value: indicator.maxPercent, color: PREMIUM_FILL_STYLE.positiveColor, positive: true },
		{ value: indicator.minPercent, color: PREMIUM_FILL_STYLE.negativeColor, positive: false }
	];
	ctx.save();
	ctx.beginPath();
	ctx.rect(x, y, width, height);
	ctx.clip();
	for (const side of sides) {
		if (side.value === 0) continue;
		const edgeY = indicator.percentToPaneY(side.value, y, height);
		const gradient = ctx.createLinearGradient(0, zeroY, 0, edgeY);
		// Fade faster away from zero, normalized independently to each visible extreme.
		// Intermediate stops approximate the curve while preserving transparent endpoints.
		const steps = 16;
		for (let step = 0; step <= steps; step++) {
			const distance = step / steps;
			const opacity =
				PREMIUM_FILL_STYLE.maxOpacity * (1 - distance) ** PREMIUM_FILL_STYLE.fadePower;
			gradient.addColorStop(distance, indicatorColorWithOpacity(side.color, opacity));
		}
		ctx.save();
		// Splitting at zero colors every crossing exactly, without painting outside the curve.
		ctx.beginPath();
		ctx.rect(x, side.positive ? y : zeroY, width, side.positive ? zeroY - y : y + height - zeroY);
		ctx.clip();
		ctx.beginPath();
		for (let i = 0; i < bars.length; i++) {
			const bar = bars[i];
			const previous = bars[i - 1];
			const next = bars[i + 1];
			if (!continuousPremium(previous, bar)) ctx.moveTo(bar.x, zeroY);
			ctx.lineTo(bar.x, indicator.percentToPaneY(bar.percent, y, height));
			if (!continuousPremium(bar, next)) {
				ctx.lineTo(bar.x, zeroY);
				ctx.closePath();
			}
		}
		ctx.fillStyle = gradient;
		ctx.fill();
		ctx.restore();
	}
	ctx.restore();
}
