import { FUNDING_FILL_STYLE, indicatorColorWithOpacity } from '../../shared/indicatorPalette.js';

/** Fill only the area between each continuous funding trace and its zero baseline. */
export function renderFundingArea(ctx, indicator, x, y, width, height, bars) {
	if (bars.length < 2 || width <= 0 || height <= 0) return;
	const zeroY = indicator.percentToPaneY(0, y, height);
	const sides = [
		{ value: indicator.maxPercent, color: FUNDING_FILL_STYLE.positiveColor, positive: true },
		{ value: indicator.minPercent, color: FUNDING_FILL_STYLE.negativeColor, positive: false }
	];
	ctx.save();
	ctx.beginPath();
	ctx.rect(x, y, width, height);
	ctx.clip();
	for (const side of sides) {
		if (side.value === 0) continue;
		const edgeY = indicator.percentToPaneY(side.value, y, height);
		const gradient = ctx.createLinearGradient(0, zeroY, 0, edgeY);
		gradient.addColorStop(0, indicatorColorWithOpacity(side.color, FUNDING_FILL_STYLE.maxOpacity));
		gradient.addColorStop(1, indicatorColorWithOpacity(side.color, 0));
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
			if (!previous || previous.index + 1 !== bar.index) ctx.moveTo(bar.x, zeroY);
			ctx.lineTo(bar.x, indicator.percentToPaneY(bar.percent, y, height));
			if (!next || bar.index + 1 !== next.index) {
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
