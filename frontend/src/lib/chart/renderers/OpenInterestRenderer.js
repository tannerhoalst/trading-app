import { openInterestCandle, openInterestClose } from '../../indicators/openInterest.js';
import { INDICATOR_PALETTE } from '../../shared/indicatorPalette.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { renderPaneBackground } from './ScoreBackground.js';
import { renderIndicatorTrace } from './IndicatorTrace.js';
import { INDICATOR_LABELS } from '../core/panels.js';

const formatOpenInterest = new Intl.NumberFormat('en-US', { maximumFractionDigits: 3 });
function changeOf(bar) {
	const candle = openInterestCandle(bar);
	return candle ? candle.close - candle.open : null;
}

export class OpenInterestRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest' });
		this.name = INDICATOR_LABELS.cvd;
	}

	formatDisplayValue(value) {
		return formatOpenInterest.format(value);
	}

	updateRange() {
		let magnitude = 0;
		let minClose = Infinity;
		let maxClose = -Infinity;
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		for (const bar of bars) {
			const close = openInterestClose(bar);
			if (close === null) continue;
			minClose = Math.min(minClose, close);
			maxClose = Math.max(maxClose, close);
			magnitude = Math.max(magnitude, Math.abs(changeOf(bar) ?? 0));
		}
		this.currentMin = minClose;
		this.currentMax = maxClose;
		this.maxAbsChange = magnitude || 1;
	}

	getCursorReadout(localY, height) {
		this.updateRange();
		if (!Number.isFinite(this.currentMin)) return null;
		return super.getCursorReadout(localY, height);
	}

	renderGuides(ctx, x, y, width, height) {
		renderPaneBackground(this, ctx, x, y, width, height, (bar) => bar.openInterestZScore);
	}

	valueToPaneY(value, y, height) {
		if (this.currentMin === this.currentMax) return y + height / 2;
		return super.valueToPaneY(value, y, height);
	}

	renderValues(ctx, x, y, width, height, visible) {
		const zero = y + height / 2;
		const maxBodyHeight = Math.max(0, height / 2 - 5);
		renderIndicatorTrace(this, ctx, x, y, width, height, visible, openInterestClose, '#ffffff');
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
			const body = Math.max(pixel, (Math.abs(change) / this.maxAbsChange) * maxBodyHeight);
			ctx.fillStyle =
				change > 0 ? INDICATOR_PALETTE.green : change < 0 ? INDICATOR_PALETTE.red : '#999';
			const top = change > 0 ? zero - body : change < 0 ? zero : zero - pixel / 2;
			ctx.fillRect(center - barWidth / 2, top, barWidth, body);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		const last = bars.at(-1);
		const close =
			openInterestClose(last) ?? (last?.closed === false ? openInterestClose(bars.at(-2)) : null);
		renderValueAxis(this, ctx, x, y, width, height, [{ value: close, color: this.valueBoxColor }]);
	}
}
