import { openInterestCandle } from '../../indicators/openInterest.js';
import { INDICATOR_PALETTE } from '../../shared/indicatorPalette.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { renderPaneBackground } from './ScoreBackground.js';
import { renderIndicatorTrace } from './IndicatorTrace.js';

const formatChange = new Intl.NumberFormat('en-US', { maximumFractionDigits: 3 });
function changeOf(bar) {
	const candle = openInterestCandle(bar);
	return candle ? candle.close - candle.open : null;
}

export class OpenInterestRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest' });
		this.name = 'Open Interest';
	}

	formatDisplayValue(value) {
		return formatChange.format(value);
	}

	updateRange() {
		let magnitude = 0;
		let minClose = Infinity;
		let maxClose = -Infinity;
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		for (const bar of bars) {
			const candle = openInterestCandle(bar);
			if (!candle) continue;
			minClose = Math.min(minClose, candle.close);
			maxClose = Math.max(maxClose, candle.close);
			magnitude = Math.max(magnitude, Math.abs(candle.close - candle.open));
		}
		this.minClose = minClose;
		this.maxClose = maxClose;
		this.currentMax = magnitude || 1;
		this.currentMin = -this.currentMax;
	}

	getCursorReadout(localY, height) {
		this.updateRange();
		return super.getCursorReadout(localY, height);
	}

	renderGuides(ctx, x, y, width, height) {
		renderPaneBackground(this, ctx, x, y, width, height, (bar) => bar.openInterestZScore);
	}

	renderValues(ctx, x, y, width, height, visible) {
		const zero = this.valueToPaneY(0, y, height);
		renderIndicatorTrace(
			this,
			ctx,
			x,
			y,
			width,
			height,
			visible,
			(bar) => openInterestCandle(bar)?.close,
			'#ffffff',
			(close) =>
				this.maxClose === this.minClose
					? zero
					: y + 5 + ((this.maxClose - close) / (this.maxClose - this.minClose)) * (height - 10)
		);
		const barWidth = this.timeScale.getBarWidth();
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		const pixel = 1 / (ctx.getTransform?.().a || 1);
		for (const [offset, bar] of visible.data.entries()) {
			const change = changeOf(bar);
			if (change === null) continue;
			const center = this.timeScale.indexToX((visible.fromIndex ?? 0) + offset);
			const body = Math.max(pixel, Math.abs(this.valueToPaneY(change, y, height) - zero));
			ctx.fillStyle =
				change > 0 ? INDICATOR_PALETTE.green : change < 0 ? INDICATOR_PALETTE.red : '#999';
			const top = change > 0 ? zero - body : change < 0 ? zero : zero - pixel / 2;
			ctx.fillRect(center - barWidth / 2, top, barWidth, body);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: changeOf(bars.at(-1)), color: this.valueBoxColor }
		]);
	}
}
