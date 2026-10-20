import { rollingCvd } from '../../indicators/rollingCvd.js';
import { flowExhaustion } from '../../indicators/flowExhaustion.js';
import { SIGNAL_PALETTE } from '../../shared/indicatorPalette.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';
import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { renderCvdBackground } from './CvdBackground.js';

/** Open interest over flow-exhaustion setups, with an original-CVD comparison mode. */
export class OpenInterestCvdRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'openInterest', showMidline: false });
		this.name = 'Open Interest';
		this.results = [];
		this.cachedRevision = null;
		this.cachedSeries = null;
		this.backgroundMode = 'exhaustion';
		this.cachedMode = null;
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
			this.cachedMode === this.backgroundMode &&
			this.cachedRevision !== undefined
		)
			return;
		const bars = this.dataSeries?.bars ?? [];
		// Store snapshots include hidden trade-flow history; never renormalize them after clipping.
		const field = this.backgroundMode === 'original' ? 'rollingCvd' : 'flowExhaustion';
		const interval = bars.length > 1 ? bars[1].time - bars[0].time : 300_000;
		const fallback = bars.some((bar) => !bar[field])
			? field === 'rollingCvd'
				? rollingCvd(bars)
				: flowExhaustion(bars, interval)
			: [];
		this.results = bars.map((bar, index) => bar[field] ?? fallback[index]);
		this.cachedMode = this.backgroundMode;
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
		renderCvdBackground(ctx, this.results, this.timeScale, visible, y, height);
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
		if (this.backgroundMode === 'exhaustion') {
			renderFlowConfirmations(ctx, this.results, this.timeScale, visible, y, height);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: bars.at(-1)?.openInterest ?? null, color: this.valueBoxColor }
		]);
	}
}

/** The last candle is still forming. Never paint its provisional confirmation. */
export function renderFlowConfirmations(ctx, results, timeScale, visible, y, height) {
	const from = visible.fromIndex ?? 0;
	const to = Math.min(results.length - 1, from + visible.data.length);
	for (let i = from; i < to; i++) {
		const signal = results[i]?.signal;
		if (!signal) continue;
		const buy = signal === 'buy';
		const x = timeScale.indexToX(i);
		const tip = buy ? y + height - 12 : y + 12;
		const base = tip + (buy ? 7 : -7);
		ctx.beginPath();
		ctx.moveTo(x, tip);
		ctx.lineTo(x - 4, base);
		ctx.lineTo(x + 4, base);
		ctx.closePath();
		ctx.strokeStyle = '#000';
		ctx.lineWidth = 2;
		ctx.stroke();
		ctx.fillStyle = buy ? SIGNAL_PALETTE.cyan : SIGNAL_PALETTE.red;
		ctx.fill();
	}
}
