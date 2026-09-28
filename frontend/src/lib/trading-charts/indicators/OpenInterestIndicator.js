import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './AggregateIndicators.js';
import { openInterestCandle } from '../../utils/openInterest.js';
import { formatGroupedInteger } from '../../utils/numberFormat.js';

/** Observed aggregate BTC OI candles, scaled to visible highs and lows. */
export class OpenInterestIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest' });
		this.name = 'Aggregate Open Interest';
	}

	formatDisplayValue(value) {
		return formatGroupedInteger(value);
	}

	updateRange() {
		const candles = (this.timeScale?.getVisibleData()?.data ?? [])
			.map(openInterestCandle)
			.filter(Boolean);
		this.currentMin = candles.length ? Math.min(...candles.map((candle) => candle.low)) : 0;
		this.currentMax = candles.length ? Math.max(...candles.map((candle) => candle.high)) : 1;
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

	renderValues(ctx, x, y, width, height, visible) {
		const bodyWidth = Math.max(1, Math.min(16, (this.timeScale.getBarWidth?.() ?? 3) * 0.72));
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (let index = 0; index < visible.data.length; index++) {
			const candle = openInterestCandle(visible.data[index]);
			const barX = this.timeScale.indexToX((visible.fromIndex ?? 0) + index);
			if (!candle || !Number.isFinite(barX)) continue;
			ctx.strokeStyle = '#9ca3af';
			ctx.lineWidth = 1;
			ctx.beginPath();
			ctx.moveTo(barX, this.valueToPaneY(candle.high, y, height));
			ctx.lineTo(barX, this.valueToPaneY(candle.low, y, height));
			ctx.stroke();
			const openY = this.valueToPaneY(candle.open, y, height);
			const closeY = this.valueToPaneY(candle.close, y, height);
			ctx.fillStyle = candle.close < candle.open ? '#ef4444' : '#3b82f6';
			ctx.fillRect(
				barX - bodyWidth / 2,
				Math.min(openY, closeY),
				bodyWidth,
				Math.max(1, Math.abs(closeY - openY))
			);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		const last = openInterestCandle(bars.at(-1));
		renderValueAxis(this, ctx, x, y, width, height, [
			{
				value: last?.close ?? null,
				color: last && last.close < last.open ? '#ef4444' : '#3b82f6'
			}
		]);
	}
}
