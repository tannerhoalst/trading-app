export const CHART_FONT_FAMILY = 'Inter, ui-sans-serif, system-ui, sans-serif';
export const PRICE_BOX_COLOR = '#667586';
export const AXIS_VALUE_BOX_COLOR = '#495769';
export const AXIS_SEPARATOR_COLOR = '#333';
export const AXIS_VALUE_POINTER_WIDTH = 6;

/** Align tick labels with the rectangular text area to the right of the chevron tip. */
export function axisLabelCenter(x, width) {
	return x + (width + AXIS_VALUE_POINTER_WIDTH) / 2;
}

/** A crisp, one-physical-pixel divider inside the black axis gutter. */
export function drawAxisSeparator(ctx, x, y, height) {
	ctx.save();
	ctx.fillStyle = AXIS_SEPARATOR_COLOR;
	const pixelRatio = ctx.getTransform?.().a || 1;
	ctx.fillRect(Math.round(x * pixelRatio) / pixelRatio, y, 1 / pixelRatio, height);
	ctx.restore();
}
