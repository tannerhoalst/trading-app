import { AXIS_VALUE_POINTER_WIDTH, CHART_FONT_FAMILY, axisLabelCenter } from './axisStyle.js';
const AXIS_VALUE_FONT_SIZE = 11;
// Two pixels of vertical padding above and below the shared price/indicator font.
export const AXIS_VALUE_LABEL_HEIGHT = AXIS_VALUE_FONT_SIZE + 4;

/** The price axis and indicator axes share one full-height chevron label. */
export function drawAxisValueLabel(ctx, { x, y, width, text, color, textColor = '#ffffff' }) {
	const height = AXIS_VALUE_LABEL_HEIGHT;
	const pointerWidth = AXIS_VALUE_POINTER_WIDTH;
	const outlineWidth = 1 / (ctx.getTransform?.().a || 1);
	const inset = outlineWidth / 2;
	// Keep the chevron symmetric even when the label moves to avoid overlap or pane edges.
	const pointerY = y + height / 2;
	ctx.save();
	ctx.fillStyle = color;
	ctx.beginPath();
	ctx.moveTo(x + pointerWidth, y + inset);
	ctx.lineTo(x + width - inset, y + inset);
	ctx.lineTo(x + width - inset, y + height - inset);
	ctx.lineTo(x + pointerWidth, y + height - inset);
	ctx.lineTo(x + inset, pointerY);
	ctx.closePath();
	ctx.globalAlpha = 0.45;
	ctx.fill();
	ctx.globalAlpha = 1;
	ctx.strokeStyle = color;
	ctx.lineWidth = outlineWidth;
	ctx.lineJoin = 'round';
	ctx.setLineDash([]);
	ctx.stroke();
	ctx.fillStyle = textColor;
	ctx.font = `bold ${AXIS_VALUE_FONT_SIZE}px ${CHART_FONT_FAMILY}`;
	ctx.textAlign = 'center';
	ctx.textBaseline = 'middle';
	ctx.fillText(text, axisLabelCenter(x, width), y + height / 2);
	ctx.restore();
}
