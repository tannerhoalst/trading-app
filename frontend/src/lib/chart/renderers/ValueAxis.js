import { CHART_FONT_FAMILY, axisLabelCenter, drawAxisSeparator } from './axisStyle.js';
import { AXIS_VALUE_LABEL_HEIGHT, drawAxisValueLabel } from './AxisValueLabel.js';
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
	ctx.fillStyle = '#000';
	ctx.fillRect(x, y, width, height);
	drawAxisSeparator(ctx, x, y, height);
	ctx.fillStyle = '#ffffff';
	ctx.font = `11px ${CHART_FONT_FAMILY}`;
	ctx.textAlign = 'center';
	ctx.textBaseline = 'middle';
	const markers = values
		.filter((marker) => Number.isFinite(marker.value))
		.map((marker) => ({
			...marker,
			y: Math.max(
				y,
				Math.min(
					y + height - AXIS_VALUE_LABEL_HEIGHT,
					indicator.valueToPaneY(marker.value, y, height) - AXIS_VALUE_LABEL_HEIGHT / 2
				)
			)
		}));
	const labels = selectSpacedAxisLabels(
		ticks.map((value) => ({
			value,
			y: Math.max(y + 7, Math.min(y + height - 7, indicator.valueToPaneY(value, y, height)))
		})),
		{
			top: y,
			bottom: y + height,
			blockedRanges: markers.map((marker) => ({
				min: marker.y - 7,
				max: marker.y + AXIS_VALUE_LABEL_HEIGHT + 7
			}))
		}
	);
	for (const label of labels) {
		ctx.fillText(indicator.formatDisplayValue(label.value), axisLabelCenter(x, width), label.y);
	}
	for (const marker of markers) {
		drawAxisValueLabel(ctx, {
			x,
			y: marker.y,
			width,
			text: indicator.formatDisplayValue(marker.value),
			color: marker.color
		});
	}
	ctx.restore();
}
