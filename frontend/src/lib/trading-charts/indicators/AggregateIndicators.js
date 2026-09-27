import { PremiumIndicator } from './PremiumIndicator.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { selectSpacedAxisLabels } from '../../utils/axisTicks.js';

export const CVD_SERIES = [
	{ field: 'spotCvd', label: 'Spot', color: '#3b82f6' },
	{ field: 'perpCvd', label: 'Perp', color: '#ef4444' },
	{ field: 'combinedCvd', label: 'Sum', color: '#facc15' }
];

export function combinedCvd(bar) {
	return Number.isFinite(bar?.spotCvd) && Number.isFinite(bar?.perpCvd)
		? bar.spotCvd + bar.perpCvd
		: null;
}

function fieldValue(bar, field) {
	const value = field === 'combinedCvd' ? combinedCvd(bar) : bar?.[field];
	return Number.isFinite(value) ? value : null;
}

function renderTrace(indicator, ctx, visible, field, color, y, height) {
	ctx.strokeStyle = color;
	ctx.fillStyle = color;
	ctx.lineWidth = 1.5;
	ctx.beginPath();
	let previous = false;
	for (let index = 0; index < visible.data.length; index++) {
		const value = fieldValue(visible.data[index], field);
		const x = indicator.timeScale.indexToX((visible.fromIndex ?? 0) + index);
		if (value === null || !Number.isFinite(x)) {
			previous = false;
			continue;
		}
		const pointY = indicator.valueToPaneY(value, y, height);
		if (previous) ctx.lineTo(x, pointY);
		else ctx.moveTo(x, pointY);
		ctx.fillRect(x - 1, pointY - 1, 2, 2);
		previous = true;
	}
	ctx.stroke();
}

function renderValueAxis(indicator, ctx, x, y, width, height, values) {
	if (height <= 0) return;
	const badges = values
		.filter(({ value }) => value !== null)
		.map((badge) => ({ ...badge, targetY: indicator.valueToPaneY(badge.value, y, height) }))
		.sort((left, right) => left.targetY - right.targetY);
	const boxHeight = Math.min(20, height / Math.max(1, badges.length));
	// Keep readings legible when values meet, including at pane edges.
	for (let index = 0; index < badges.length; index++) {
		const badge = badges[index];
		badge.top = Math.max(
			y,
			badge.targetY - boxHeight / 2,
			index > 0 ? badges[index - 1].top + boxHeight : y
		);
	}
	for (let index = badges.length - 1; index >= 0; index--) {
		badges[index].top = Math.min(
			badges[index].top,
			(index + 1 < badges.length ? badges[index + 1].top : y + height) - boxHeight
		);
	}
	ctx.save();
	ctx.fillStyle = '#0E1013';
	ctx.fillRect(x, y, width, height);
	ctx.fillStyle = '#666';
	ctx.font = '10px monospace';
	ctx.textAlign = 'right';
	ctx.textBaseline = 'middle';
	const labels = selectSpacedAxisLabels(
		indicator.axisValues().map((value) => ({ value, y: indicator.valueToPaneY(value, y, height) })),
		{
			top: y,
			bottom: y + height,
			blockedRanges: badges.map(({ top }) => ({ min: top - 7, max: top + boxHeight + 7 }))
		}
	);
	for (const label of labels) {
		ctx.fillText(indicator.formatDisplayValue(label.value), x + width - 5, label.y);
	}
	for (const badge of badges) {
		ctx.fillStyle = badge.color;
		ctx.fillRect(x + 6, badge.top, width - 6, boxHeight);
		ctx.beginPath();
		ctx.moveTo(x + 6, badge.top + boxHeight / 2 - 4);
		ctx.lineTo(x, badge.targetY);
		ctx.lineTo(x + 6, badge.top + boxHeight / 2 + 4);
		ctx.closePath();
		ctx.fill();
		ctx.fillStyle = badge.field === 'combinedCvd' ? '#111827' : '#ffffff';
		ctx.font = 'bold 10px monospace';
		ctx.textAlign = 'center';
		ctx.fillText(
			indicator.formatDisplayValue(badge.value),
			x + width / 2 + 3,
			badge.top + boxHeight / 2
		);
	}
	ctx.restore();
}

export class CombinedCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'combinedCvd', valueBoxColor: '#854d0e' });
		this.name = 'Aggregate CVD';
	}

	updateRange() {
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		const values = bars.flatMap((bar) => CVD_SERIES.map(({ field }) => fieldValue(bar, field)));
		super.updateRange(values);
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
		const last = bars.at(-1);
		renderValueAxis(
			this,
			ctx,
			x,
			y,
			width,
			height,
			CVD_SERIES.map((series) => ({
				...series,
				value: fieldValue(last, series.field)
			}))
		);
	}
}

export class FundingIndicator extends PremiumIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'fundingRate', positiveColor: '#22c55e', negativeColor: '#ef4444' });
		this.name = 'Aggregate Implied Funding';
	}

	readBasisPoints(bar) {
		return Number.isFinite(bar?.fundingRate) ? bar.fundingRate * 10000 : null;
	}

	formatDisplayValue(value) {
		return `${value > 0 ? '+' : ''}${(value * 100).toFixed(4)}%`;
	}

	formatAxisValue(percent) {
		return this.formatDisplayValue(percent / 100);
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
		super({ ...options, field: 'liquidations', valueBoxColor: '#15803d' });
		this.name = 'Aggregate Liquidations';
	}

	formatDisplayValue(value) {
		return `$${super.formatDisplayValue(Math.abs(value))}`;
	}

	updateRange() {
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		const values = bars.flatMap((bar) =>
			LIQUIDATION_SERIES.map((series) => liquidationValue(bar, series))
		);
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
			}))
		);
	}
}
