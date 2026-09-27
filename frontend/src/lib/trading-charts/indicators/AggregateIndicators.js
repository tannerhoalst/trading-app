import { SignedFlowIndicator } from './SignedFlowIndicator.js';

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

function caption(ctx, x, y, text, color = '#94a3b8') {
	ctx.font = '10px monospace';
	ctx.textAlign = 'left';
	ctx.textBaseline = 'middle';
	const width = ctx.measureText(text).width + 10;
	ctx.fillStyle = 'rgba(0, 0, 0, 0.85)';
	ctx.fillRect(x - 3, y - 7, width, 14);
	ctx.fillStyle = color;
	ctx.fillText(text, x, y);
	return width;
}

function coverage(mask) {
	return (Number(mask) >>> 0).toString(2).replaceAll('0', '').length;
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
		let legendX = x + 8;
		const last = visible.data.at(-1);
		for (const series of CVD_SERIES) {
			const value = fieldValue(last, series.field);
			const text = `${series.label} ${value === null ? '—' : this.formatDisplayValue(value)}`;
			legendX += caption(ctx, legendX, y + height - 11, text, series.color) + 6;
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		super.renderYAxis(
			ctx,
			x,
			y,
			width,
			height,
			bars.map((bar) => ({ ...bar, combinedCvd: combinedCvd(bar) }))
		);
	}
}

export class FundingIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'fundingRate', valueBoxColor: '#6d28d9' });
		this.name = 'Aggregate Implied Funding';
	}

	formatDisplayValue(value) {
		return `${value > 0 ? '+' : ''}${(value * 100).toFixed(4)}%`;
	}

	updateRange(values) {
		const magnitude = Math.max(0.00001, ...values.map(Math.abs)) * 1.15;
		this.currentMin = -magnitude;
		this.currentMax = magnitude;
	}

	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		renderTrace(this, ctx, visible, this.field, '#c084fc', y, height);
		const last = visible.data.at(-1);
		const count = coverage(last?.fundingVenues);
		caption(
			ctx,
			x + 8,
			y + height - 11,
			count ? `${count}/4 venues · 24h BTC volume` : 'Waiting for funding data'
		);
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		// Do not label a stale earlier observation as the current funding rate.
		super.renderYAxis(ctx, x, y, width, height, bars.slice(-1));
	}
}

export class LiquidationsIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'liquidations', valueBoxColor: '#9a3412' });
		this.name = 'Aggregate Liquidations';
	}

	formatDisplayValue(value) {
		return `$${super.formatDisplayValue(value)}`;
	}

	updateRange(values) {
		this.currentMin = 0;
		this.currentMax = Math.max(1, ...values) * 1.15;
	}

	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		const baseline = this.valueToPaneY(0, y, height);
		const barWidth = Math.max(1, (this.timeScale.getBarWidth?.() ?? 3) * 0.8);
		for (let index = 0; index < visible.data.length; index++) {
			const bar = visible.data[index];
			if (!Number.isFinite(bar.liquidations) || bar.liquidations <= 0) continue;
			const barX = this.timeScale.indexToX((visible.fromIndex ?? 0) + index);
			if (!Number.isFinite(barX)) continue;
			const barY = this.valueToPaneY(bar.liquidations, y, height);
			ctx.fillStyle = bar.liquidationPartial ? '#9a6845' : '#fb923c';
			ctx.fillRect(barX - barWidth / 2, barY, barWidth, Math.max(1, baseline - barY));
		}
		const last = visible.data.at(-1);
		const count = coverage(last?.liquidationVenues);
		caption(
			ctx,
			x + 8,
			y + height - 11,
			count
				? `${count}/3 feeds · sampled · HL unavailable${last.liquidationPartial ? ' · partial candle' : ''}`
				: 'Waiting for liquidation feeds · HL unavailable'
		);
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		super.renderYAxis(ctx, x, y, width, height, bars.slice(-1));
	}
}
