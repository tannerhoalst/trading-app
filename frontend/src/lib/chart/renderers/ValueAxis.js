import { drawAxisValuePointer } from './AxisValuePointer.js';
import { generateInteriorTicks, selectSpacedAxisLabels } from '../core/axisTicks.js';

export function renderValueAxis(
	indicator,
	ctx,
	x,
	y,
	width,
	height,
	values,
	ticks = generateInteriorTicks(indicator.currentMin, indicator.currentMax, 5)
) {
	if (height <= 0) return;
	ctx.save();
	ctx.beginPath();
	ctx.rect(x, y, width, height);
	ctx.clip();
	ctx.fillStyle = '#0E1013';
	ctx.fillRect(x, y, width, height);
	ctx.fillStyle = '#808080';
	ctx.font = '11px monospace';
	ctx.textAlign = 'right';
	ctx.textBaseline = 'middle';
	const labels = selectSpacedAxisLabels(
		ticks.map((value) => ({
			value,
			y: Math.max(y + 7, Math.min(y + height - 7, indicator.valueToPaneY(value, y, height)))
		})),
		{
			top: y,
			bottom: y + height
		}
	);
	for (const label of labels) {
		ctx.fillText(indicator.formatDisplayValue(label.value), x + width - 5, label.y);
	}
	for (const [index, marker] of values.entries()) {
		if (!Number.isFinite(marker.value)) continue;
		// Horizontal slots keep nearby markers visible without shifting their values.
		drawAxisValuePointer(ctx, {
			x: x + index * 9,
			y: indicator.valueToPaneY(marker.value, y, height),
			color: marker.color
		});
	}
	ctx.restore();
}
