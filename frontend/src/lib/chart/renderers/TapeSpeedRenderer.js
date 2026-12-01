import { renderPaneBackground } from './ScoreBackground.js';
import { renderIndicatorTrace } from './IndicatorTrace.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';

const COLOR = '#ff9900';
const countOf = (bar) =>
	Number.isSafeInteger(bar?.tradeCount) && bar.tradeCount >= 0 ? bar.tradeCount : null;

/** Combined spot/perpetual trades within each displayed candle. */
export class TapeSpeedRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'tradeCount', showMidline: false });
		this.name = 'Tape Speed';
	}

	formatDisplayValue(value) {
		return formatGroupedInteger(value);
	}

	updateRange() {
		const bars = this.timeScale?.getVisibleData()?.data ?? [];
		const counts = bars.map(countOf).filter(Number.isFinite);
		this.currentMin = 0;
		this.currentMax = Math.max(1, ...counts);
	}

	getCursorReadout(localY, height) {
		this.updateRange();
		return super.getCursorReadout(localY, height);
	}

	renderGuides(ctx, x, y, width, height) {
		renderPaneBackground(this, ctx, x, y, width, height, (bar) => bar.rollingCvd?.score);
	}

	renderValues(ctx, x, y, width, height, visible) {
		renderIndicatorTrace(this, ctx, x, y, width, height, visible, countOf, COLOR, true);
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: countOf(bars.at(-1)), color: this.valueBoxColor }
		]);
	}
}
