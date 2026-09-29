export { FundingIndicator } from './FundingIndicator.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { drawAxisValuePointer } from '../AxisValuePointer.js';
import { generateInteriorTicks, selectSpacedAxisLabels } from '../../utils/axisTicks.js';

export const CVD_SERIES = [
	{ field: 'spotCvd', label: 'Spot', color: '#3b82f6' },
	{ field: 'perpCvd', label: 'Perp', color: '#ef4444' }
];

function fieldValue(bar, field) {
	const value = bar?.[field];
	return Number.isFinite(value) ? value : null;
}

function renderTrace(indicator, ctx, visible, field, color, y, height) {
	ctx.strokeStyle = color;
	ctx.lineWidth = 1;
	ctx.beginPath();
	let previous = false;
	for (let index = 0; index < visible.data.length; index++) {
		const value = indicator.normalizedValue(visible.data[index], field);
		const x = indicator.timeScale.indexToX((visible.fromIndex ?? 0) + index);
		if (value === null || !Number.isFinite(x)) {
			previous = false;
			continue;
		}
		const pointY = indicator.valueToPaneY(value, y, height);
		if (previous) ctx.lineTo(x, pointY);
		else ctx.moveTo(x, pointY);
		previous = true;
	}
	ctx.stroke();
}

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

export class AggregateCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'spotCvd', showMidline: false });
		this.seriesRanges = new Map();
		this.currentMin = 0;
		this.currentMax = 100;
		this.name = 'Aggregate CVD';
	}

	updateRange() {
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		this.currentMin = 0;
		this.currentMax = 100;
		for (const { field } of CVD_SERIES) {
			const values = bars.map((bar) => fieldValue(bar, field)).filter(Number.isFinite);
			this.seriesRanges.set(
				field,
				values.length ? { min: Math.min(...values), max: Math.max(...values) } : null
			);
		}
	}

	normalizedValue(bar, field) {
		const value = fieldValue(bar, field);
		const range = this.seriesRanges.get(field);
		if (value === null || !range) return null;
		return range.max === range.min ? 50 : ((value - range.min) / (range.max - range.min)) * 100;
	}

	formatDisplayValue(value) {
		return `${value.toFixed(0)}%`;
	}

	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (const series of CVD_SERIES) {
			renderTrace(this, ctx, visible, series.field, series.color, y, height);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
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
		for (const value of [0, 50, 100]) {
			const labelY = Math.max(y + 7, Math.min(y + height - 7, this.valueToPaneY(value, y, height)));
			ctx.fillText(this.formatDisplayValue(value), x + width - 5, labelY);
		}

		const last = bars.at(-1);
		for (const [index, series] of CVD_SERIES.entries()) {
			const value = this.normalizedValue(last, series.field);
			if (value === null) continue;
			const pointerY = this.valueToPaneY(value, y, height);
			// Separate horizontal slots keep both colors visible when the values coincide.
			drawAxisValuePointer(ctx, { x: x + index * 9, y: pointerY, color: series.color });
		}
		ctx.restore();
	}
}

export const LIQUIDATION_SERIES = [
	{ field: 'shortLiquidations', color: '#22c55e', partialColor: '#15803d', direction: 1 },
	{ field: 'longLiquidations', color: '#ef4444', partialColor: '#991b1b', direction: -1 }
];

function liquidationValue(bar, series) {
	const value = bar?.[series.field];
	return Number.isFinite(value) && value >= 0 ? value * series.direction : null;
}

export class LiquidationsIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'liquidations', valueBoxColor: '#15803d', showMidline: false });
		this.name = 'Aggregate Liquidations';
		this.maxLiquidation = 0;
	}

	formatDisplayValue(value) {
		return `${value < 0 ? '-' : ''}$${super.formatDisplayValue(Math.abs(value))}`;
	}

	updateRange() {
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		const values = bars.flatMap((bar) =>
			LIQUIDATION_SERIES.map((series) => liquidationValue(bar, series))
		);
		this.maxLiquidation = Math.max(0, ...values.filter(Number.isFinite).map(Math.abs));
		super.updateRange(values);
		this.currentMin *= 1.15;
		this.currentMax *= 1.15;
	}

	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		const baseline = this.valueToPaneY(0, y, height);
		const barWidth = Math.max(1, Math.min(12, (this.timeScale.getBarWidth?.() ?? 3) * 0.72));
		for (let index = 0; index < visible.data.length; index++) {
			const bar = visible.data[index];
			const barX = this.timeScale.indexToX((visible.fromIndex ?? 0) + index);
			if (!Number.isFinite(barX)) continue;
			for (const series of LIQUIDATION_SERIES) {
				const value = liquidationValue(bar, series);
				if (value === null || value === 0) continue;
				const barY = this.valueToPaneY(value, y, height);
				ctx.fillStyle = bar.liquidationPartial ? series.partialColor : series.color;
				ctx.fillRect(
					barX - barWidth / 2,
					Math.min(baseline, barY),
					barWidth,
					Math.max(1, Math.abs(baseline - barY))
				);
			}
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		const last = bars.at(-1);
		renderValueAxis(
			this,
			ctx,
			x,
			y,
			width,
			height,
			LIQUIDATION_SERIES.map((series) => ({
				...series,
				value: liquidationValue(last, series)
			})).filter(({ value }) => value !== 0),
			this.maxLiquidation > 0 ? [-this.maxLiquidation, 0, this.maxLiquidation] : [0]
		);
	}
}
