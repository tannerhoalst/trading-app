import { rollingCvd, imbalanceColor } from '../../indicators/rollingCvd.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';

/** Raw BTC open interest over a causal, fixed-window perp-minus-spot background. */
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
			.map((bar) => bar.openInterest)
			.filter((value) => Number.isFinite(value) && value > 0);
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
		this.results = rollingCvd(this.dataSeries?.bars ?? []);
		this.cachedSeries = this.dataSeries;
		this.cachedRevision = this.dataSeries?.revision;
	}

	renderValues(ctx, x, y, width, height, visible) {
		this.updateScores();
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		const from = visible.fromIndex ?? 0;
		const barWidth = this.timeScale.getBarTotalWidth();
		for (let index = 0; index < visible.data.length; index++) {
			const result = this.results[from + index];
			if (!Number.isFinite(result?.score) || result.score === 0) continue;
			const center = this.timeScale.indexToX(from + index);
			ctx.fillStyle = imbalanceColor(result.score);
			// Full candle slot, including inter-candle spacing, from pane top to bottom.
			ctx.fillRect(center - barWidth / 2, y, barWidth, height);
		}
		// A thin white trace stays distinct from both background colors.
		ctx.beginPath();
		let previous = false;
		for (let index = 0; index < visible.data.length; index++) {
			const value = visible.data[index].openInterest;
			if (!Number.isFinite(value) || value <= 0) {
				previous = false;
				continue;
			}
			const pointX = this.timeScale.indexToX(from + index);
			const pointY = this.valueToPaneY(value, y, height);
			if (previous) ctx.lineTo(pointX, pointY);
			else {
				ctx.moveTo(pointX - 0.5, pointY);
				ctx.lineTo(pointX, pointY);
			}
			previous = true;
		}
		ctx.lineJoin = 'round';
		ctx.setLineDash([]);
		ctx.strokeStyle = '#ffffff';
		// One physical pixel, matching the tape-speed trace.
		ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
		ctx.stroke();
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: bars.at(-1)?.openInterest ?? null, color: '#ffffff' }
		]);
	}
}
