import { rollingCvd } from '../../indicators/rollingCvd.js';
import { openInterestCandle } from '../../indicators/openInterest.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { renderCvdBackground } from './CvdBackground.js';
import { renderCandles } from './Candles.js';

/** Open interest over the trailing 1,440-candle perp-minus-spot CVD background. */
export class OpenInterestCvdRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest', showMidline: false });
		this.name = 'Open Interest';
		this.results = [];
		this.cachedRevision = null;
		this.cachedSeries = null;
	}

	formatDisplayValue(value) {
		return formatGroupedInteger(value);
	}

	updateRange() {
		const values = (this.timeScale?.getVisibleData()?.data ?? [])
			.map(openInterestCandle)
			.flatMap((candle) => (candle ? [candle.low, candle.high] : []));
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
		const bars = this.dataSeries?.bars ?? [];
		// Store snapshots include hidden trade-flow history; never renormalize them after clipping.
		const fallback = bars.some((bar) => !bar.rollingCvd) ? rollingCvd(bars) : [];
		this.results = bars.map((bar, index) => bar.rollingCvd ?? fallback[index]);
		this.cachedSeries = this.dataSeries;
		this.cachedRevision = this.dataSeries?.revision;
	}

	renderValues(ctx, x, y, width, height, visible) {
		this.updateScores();
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		renderCvdBackground(ctx, this.results, this.timeScale, visible, y, height);
		ctx.setLineDash([]);
		renderCandles(
			ctx,
			visible,
			{ y },
			{
				width: x + width,
				timeScale: this.timeScale,
				priceScale: { priceToY: (value) => this.valueToPaneY(value, 0, height) }
			},
			openInterestCandle
		);
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: openInterestCandle(bars.at(-1))?.close ?? null, color: this.valueBoxColor }
		]);
	}
}
