import { CHART_FONT_FAMILY } from './axisStyle.js';
const AXIS_VALUE_FONT_SIZE = 11;
// Two pixels of vertical padding above and below the shared price/indicator font.
export const AXIS_VALUE_LABEL_HEIGHT = AXIS_VALUE_FONT_SIZE + 4;

/** The price axis and indicator axes share one full-height chevron label. */
export function drawAxisValueLabel(ctx, { x, y, width, text, color, textColor = '#ffffff' }) {
	const height = AXIS_VALUE_LABEL_HEIGHT;
	const pointerWidth = 6;
	// Keep the chevron symmetric even when the label moves to avoid overlap or pane edges.
	const pointerY = y + height / 2;
	ctx.save();
	ctx.fillStyle = color;
	ctx.beginPath();
	ctx.moveTo(x + pointerWidth, y);
	ctx.lineTo(x + width, y);
	ctx.lineTo(x + width, y + height);
	ctx.lineTo(x + pointerWidth, y + height);
	ctx.lineTo(x, pointerY);
	ctx.closePath();
	ctx.fill();
	ctx.fillStyle = textColor;
	ctx.font = `bold ${AXIS_VALUE_FONT_SIZE}px ${CHART_FONT_FAMILY}`;
	ctx.textAlign = 'center';
	ctx.textBaseline = 'middle';
	ctx.fillText(text, x + (width + pointerWidth) / 2, y + height / 2);
	ctx.restore();
}
