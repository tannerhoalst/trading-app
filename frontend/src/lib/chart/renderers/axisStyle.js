export const CHART_FONT_FAMILY = 'Inter, ui-sans-serif, system-ui, sans-serif';

/** A crisp, one-physical-pixel divider inside the black axis gutter. */
export function drawAxisSeparator(ctx, x, y, height) {
	ctx.save();
	ctx.fillStyle = '#333';
	const pixelRatio = ctx.getTransform?.().a || 1;
	ctx.fillRect(Math.round(x * pixelRatio) / pixelRatio, y, 1 / pixelRatio, height);
	ctx.restore();
}
