import { IndicatorRenderer } from '../IndicatorRenderer.js';
import {
	basisPointsToPercent,
	formatPremiumPercent,
	MAX_ABSOLUTE_PREMIUM_BASIS_POINTS
} from '../../utils/premium.js';
import { selectSpacedAxisLabels } from '../../utils/axisTicks.js';

const AXIS_STEPS = 4;
const VERTICAL_PADDING = 5;

function finitePremiumBasisPoints(bar) {
	const rawValue = bar?.premium;
	if (rawValue === null || rawValue === undefined || rawValue === '') return null;
	const value = Number(rawValue);
	return Number.isFinite(value) && Math.abs(value) <= MAX_ABSOLUTE_PREMIUM_BASIS_POINTS
		? value
		: null;
}

export function premiumPercentRange(basisPointValues) {
	const percentages = basisPointValues
		.map(basisPointsToPercent)
		.filter((value) => Number.isFinite(value));
	if (percentages.length === 0) return { min: -0.01, max: 0.01 };

	const min = Math.min(0, ...percentages);
	const max = Math.max(0, ...percentages);
	if (min === max) return { min: -0.01, max: 0.01 };
	return { min, max };
}

/** Zero-anchored OI-weighted perpetual premium relative to aggregate spot VWAP. */
export class PremiumIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'custom',
			field: 'premium',
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			...options
		});
		this.name = 'Aggregate Perpetual Premium (%)';
		this.positiveColor = options.positiveColor || '#ef4444';
		this.negativeColor = options.negativeColor || '#22c55e';
		this.zeroColor = options.zeroColor || '#94a3b8';
		this.valueBoxTextColor = options.valueBoxTextColor || '#ffffff';
		this.minPercent = -0.01;
		this.maxPercent = 0.01;
	}

	updateRange(basisPointValues) {
		const range = premiumPercentRange(basisPointValues);
		this.minPercent = range.min;
		this.maxPercent = range.max;
	}

	percentToPaneY(value, y, height, verticalPadding = VERTICAL_PADDING) {
		const range = this.maxPercent - this.minPercent;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		if (!Number.isFinite(value) || range <= 0) return y + verticalPadding + plotHeight / 2;
		return y + verticalPadding + ((this.maxPercent - value) / range) * plotHeight;
	}

	paneYToPercent(localY, height, verticalPadding = VERTICAL_PADDING) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) return null;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const plotY = Math.max(0, Math.min(plotHeight, localY - verticalPadding));
		return this.maxPercent - (plotY / plotHeight) * (this.maxPercent - this.minPercent);
	}

	getCursorReadout(localY, height) {
		const value = this.paneYToPercent(localY, height);
		return Number.isFinite(value) ? { value, text: formatPremiumPercent(value) } : null;
	}

	colorForValue(value) {
		return value < 0 ? this.negativeColor : value > 0 ? this.positiveColor : this.zeroColor;
	}

	axisValues() {
		const values = new Set([this.minPercent, 0, this.maxPercent]);
		for (let step = 1; step < AXIS_STEPS; step++) {
			values.add(this.minPercent + ((this.maxPercent - this.minPercent) * step) / AXIS_STEPS);
		}
		return [...values].sort((left, right) => left - right);
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		const chartWidth = width - this.yAxisWidth;
		const visible = this.timeScale?.getVisibleData();
		const bars = this.visiblePremiumBars(visible);
		this.updateRange(bars.map((bar) => bar.basisPoints));
		this.renderGuides(ctx, x, y, chartWidth, height);
		this.renderPremiumBars(ctx, x, y, chartWidth, height, bars);
		this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, bars);
	}

	visiblePremiumBars(visible) {
		if (!visible?.data?.length || !this.timeScale) return [];
		const fromIndex = visible.fromIndex ?? 0;
		const bars = [];
		for (let offset = 0; offset < visible.data.length; offset++) {
			const basisPoints = finitePremiumBasisPoints(visible.data[offset]);
			const x = this.timeScale.indexToX(fromIndex + offset);
			if (basisPoints === null || !Number.isFinite(x)) continue;
			bars.push({ basisPoints, percent: basisPointsToPercent(basisPoints), x });
		}
		return bars;
	}

	renderGuides(ctx, x, y, width, height) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (const value of this.axisValues()) {
			if (value === 0) continue;
			ctx.strokeStyle = 'rgba(148, 163, 184, 0.11)';
			ctx.lineWidth = 1;
			ctx.setLineDash([2, 5]);
			const guideY = this.percentToPaneY(value, y, height);
			ctx.beginPath();
			ctx.moveTo(x, guideY);
			ctx.lineTo(x + width, guideY);
			ctx.stroke();
		}

		const zeroY = this.percentToPaneY(0, y, height);
		ctx.strokeStyle = 'rgba(226, 232, 240, 0.58)';
		ctx.setLineDash([3, 3]);
		ctx.beginPath();
		ctx.moveTo(x, zeroY);
		ctx.lineTo(x + width, zeroY);
		ctx.stroke();
		ctx.restore();
	}

	renderPremiumBars(ctx, x, y, chartWidth, height, bars) {
		if (bars.length === 0) return;
		const zeroY = this.percentToPaneY(0, y, height);
		const barWidth = Math.max(1, Math.min(12, (this.timeScale.getBarWidth?.() || 3) * 0.72));
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();
		for (const bar of bars) {
			const valueY = this.percentToPaneY(bar.percent, y, height);
			ctx.fillStyle = this.colorForValue(bar.percent);
			ctx.fillRect(
				bar.x - barWidth / 2,
				Math.min(zeroY, valueY),
				barWidth,
				Math.max(1, Math.abs(valueY - zeroY))
			);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x, y, width, height);
		ctx.fillStyle = '#666';
		ctx.font = '10px monospace';
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';
		const latest = bars.at(-1);
		const desiredY = latest ? this.percentToPaneY(latest.percent, y, height) : null;
		const boxHeight = 20;
		const boxY = Number.isFinite(desiredY)
			? Math.max(y, Math.min(y + height - boxHeight, desiredY - boxHeight / 2))
			: null;
		const labels = selectSpacedAxisLabels(
			this.axisValues().map((value) => ({ value, y: this.percentToPaneY(value, y, height) })),
			{
				top: y,
				bottom: y + height,
				blockedRanges: Number.isFinite(boxY) ? [{ min: boxY - 2, max: boxY + boxHeight + 2 }] : []
			}
		);
		for (const label of labels) {
			ctx.fillText(formatPremiumPercent(label.value), x + width - 5, label.y);
		}

		if (!latest || !Number.isFinite(boxY)) return;
		const pointerY = Math.max(boxY + 4, Math.min(boxY + boxHeight - 4, desiredY));
		ctx.fillStyle = this.colorForValue(latest.percent);
		ctx.fillRect(x + 6, boxY, width - 6, boxHeight);
		ctx.beginPath();
		ctx.moveTo(x + 6, pointerY - 5);
		ctx.lineTo(x, pointerY);
		ctx.lineTo(x + 6, pointerY + 5);
		ctx.closePath();
		ctx.fill();
		ctx.fillStyle = this.valueBoxTextColor;
		ctx.font = 'bold 10px monospace';
		ctx.textAlign = 'center';
		ctx.fillText(formatPremiumPercent(latest.percent), x + width / 2 + 3, boxY + boxHeight / 2);
	}
}
