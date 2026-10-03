export { FundingIndicator } from './FundingIndicator.js';
import { rollingCvd, imbalanceColor } from '../../utils/rollingCvd.js';
import { formatGroupedInteger } from '../../utils/numberFormat.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { drawAxisValuePointer } from '../AxisValuePointer.js';
import { generateInteriorTicks, selectSpacedAxisLabels } from '../../utils/axisTicks.js';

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

/** Raw BTC open interest over a causal, fixed-window perp-minus-spot background. */
export class AggregateCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest', showMidline: false });
		this.name = 'Open Interest · CVD imbalance 7d';
		this.results = [];
		this.cachedRevision = null;
		this.cachedSeries = null;
	}

	formatDisplayValue(value) {
		return formatGroupedInteger(value);
	}

	updateRange() {
		const values = (this.timeScale?.getVisibleData()?.data ?? [])
			.map((bar) => bar.openInterest)
			.filter((value) => Number.isFinite(value) && value > 0);
		this.currentMin = values.length ? Math.min(...values) : 0;
		this.currentMax = values.length ? Math.max(...values) : 1;
		if (this.currentMin === this.currentMax) {
			const padding = Math.max(1, this.currentMin * 0.0001);
			this.currentMin -= padding;
			this.currentMax += padding;
		}
	}

	getCursorReadout(localY, height) {
		this.updateRange();
		return super.getCursorReadout(localY, height);
	}

	renderGuides() {}

	updateScores() {
		if (
			this.cachedSeries === this.dataSeries &&
			this.cachedRevision === this.dataSeries?.revision &&
			this.cachedRevision !== undefined
		)
			return;
		this.results = rollingCvd(this.dataSeries?.bars ?? []);
		this.cachedSeries = this.dataSeries;
		this.cachedRevision = this.dataSeries?.revision;
	}

	renderValues(ctx, x, y, width, height, visible) {
		this.updateScores();
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		const from = visible.fromIndex ?? 0;
		const barWidth = this.timeScale.getBarTotalWidth();
		for (let index = 0; index < visible.data.length; index++) {
			const result = this.results[from + index];
			if (!Number.isFinite(result?.score) || result.score === 0) continue;
			const center = this.timeScale.indexToX(from + index);
			ctx.fillStyle = imbalanceColor(result.score);
			// Full candle slot, including inter-candle spacing, from pane top to bottom.
			ctx.fillRect(center - barWidth / 2, y, barWidth, height);
		}
		// A dark casing keeps the white OI line readable at either fully opaque extreme.
		ctx.beginPath();
		let previous = false;
		for (let index = 0; index < visible.data.length; index++) {
			const value = visible.data[index].openInterest;
			if (!Number.isFinite(value) || value <= 0) {
				previous = false;
				continue;
			}
			const pointX = this.timeScale.indexToX(from + index);
			const pointY = this.valueToPaneY(value, y, height);
			if (previous) ctx.lineTo(pointX, pointY);
			else {
				ctx.moveTo(pointX - 0.5, pointY);
				ctx.lineTo(pointX, pointY);
			}
			previous = true;
		}
		ctx.lineJoin = 'round';
		ctx.setLineDash([]);
		ctx.strokeStyle = '#111827';
		ctx.lineWidth = 4;
		ctx.stroke();
		ctx.strokeStyle = '#ffffff';
		ctx.lineWidth = 1.8;
		ctx.stroke();
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: bars.at(-1)?.openInterest ?? null, color: '#ffffff' }
		]);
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
