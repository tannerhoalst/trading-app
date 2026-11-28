import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderIndicatorTrace } from './IndicatorTrace.js';
import { renderValueAxis } from './ValueAxis.js';

const hurstOf = (bar) => bar?.hurstExponent ?? null;

export class HurstIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'hurstExponent' });
	}

	formatDisplayValue(value) {
		return value.toFixed(3);
	}

	updateRange(values) {
		// Keep the 0.5 reference visible even in a persistent or quiet market.
		this.currentMin = Math.min(0.45, ...values) - 0.01;
		this.currentMax = Math.max(0.55, ...values) + 0.01;
	}

	renderGuides(ctx, x, y, width, height) {
		const mid = this.valueToPaneY(0.5, y, height);
		ctx.save();
		ctx.strokeStyle = '#424242';
		ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
		ctx.setLineDash([]);
		ctx.beginPath();
		ctx.moveTo(x, mid);
		ctx.lineTo(x + width, mid);
		ctx.stroke();
		ctx.restore();
	}

	renderValues(ctx, x, y, width, height, visible) {
		renderIndicatorTrace(this, ctx, x, y, width, height, visible, hurstOf, '#bd8065');
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		const last = bars.at(-1);
		const latestClosed = last?.closed === false ? bars.at(-2) : last;
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: hurstOf(latestClosed), color: this.valueBoxColor }
		]);
	}
}
