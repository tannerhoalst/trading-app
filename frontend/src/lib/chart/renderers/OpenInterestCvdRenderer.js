import { openInterestCandle } from '../../indicators/openInterest.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { renderCvdBackground } from './CvdBackground.js';

/** Thin white open interest line over the trailing 1,440-candle perp-minus-spot CVD z-score background. */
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
			.map((bar) => openInterestCandle(bar)?.close)
			.filter(Number.isFinite);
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
		const patch = this.dataSeries?.lastPatch;
		if (
			this.cachedSeries === this.dataSeries &&
			this.dataSeries.revision === this.cachedRevision + 1 &&
			patch &&
			!patch.structural &&
			this.results.length === bars.length
		) {
			for (const index of patch.indices) this.results[index] = bars[index].rollingCvd ?? null;
		} else this.results = bars.map((bar) => bar.rollingCvd ?? null);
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
		// Match Funding Rate: a white, one-physical-pixel trace at any display density.
		ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
		ctx.lineJoin = 'round';
		ctx.strokeStyle = '#ffffff';
		let previous = null;
		for (let offset = 0; offset < visible.data.length; offset++) {
			const value = openInterestCandle(visible.data[offset])?.close;
			const pointX = this.timeScale.indexToX((visible.fromIndex ?? 0) + offset);
			if (!Number.isFinite(value) || !Number.isFinite(pointX)) {
				previous = null; // Missing or unverified OI breaks the trace.
				continue;
			}
			const pointY = this.valueToPaneY(value, y, height);
			if (previous) {
				ctx.beginPath();
				ctx.moveTo(previous.x, previous.y);
				ctx.lineTo(pointX, pointY);
				ctx.stroke();
			}
			previous = { x: pointX, y: pointY };
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: openInterestCandle(bars.at(-1))?.close ?? null, color: this.valueBoxColor }
		]);
	}
}
