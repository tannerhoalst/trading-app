export const CHART_FONT_FAMILY = 'Inter, ui-sans-serif, system-ui, sans-serif';
export const AXIS_VALUE_BOX_COLOR = '#1e3a8a';
export const AXIS_SEPARATOR_COLOR = '#333';

/** A crisp, one-physical-pixel divider inside the black axis gutter. */
export function drawAxisSeparator(ctx, x, y, height) {
	ctx.save();
	ctx.fillStyle = AXIS_SEPARATOR_COLOR;
	const pixelRatio = ctx.getTransform?.().a || 1;
	ctx.fillRect(Math.round(x * pixelRatio) / pixelRatio, y, 1 / pixelRatio, height);
	ctx.restore();
}
