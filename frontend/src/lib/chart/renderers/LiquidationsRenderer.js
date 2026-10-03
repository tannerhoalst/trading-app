import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';

export const LIQUIDATION_SERIES = [
	{ field: 'shortLiquidations', color: '#22c55e', partialColor: '#15803d', direction: 1 },
	{ field: 'longLiquidations', color: '#ef4444', partialColor: '#991b1b', direction: -1 }
];

function liquidationValue(bar, series) {
	const value = bar?.[series.field];
	return Number.isFinite(value) && value >= 0 ? value * series.direction : null;
}

export class LiquidationsRenderer extends SignedFlowIndicator {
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
