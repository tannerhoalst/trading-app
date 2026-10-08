import { calculateIndependentVwapSignals } from '../../indicators/independentAnchoredVwap.js';

const SELL_COLOR = '#dc2626';
const BUY_COLOR = '#0d9488';

export class IndependentAnchoredVwapRenderer {
	constructor() {
		this.cacheKey = null;
		this.signals = null;
	}

	calculate(bars, options = {}) {
		// The final display candle may still be receiving trades. It contributes to the active VWAPs,
		// but cannot establish or confirm an excursion anchor until it closes.
		const closedCount = Math.max(0, bars.length - 1);
		const first = bars[0];
		const lastClosed = bars[closedCount - 1];
		const lastDisplay = bars[bars.length - 1];
		const cacheKey = [
			options.revision ?? '',
			options.sessionAnchor ?? '',
			closedCount,
			first?.time ?? 0,
			lastClosed?.time ?? 0,
			lastClosed?.high ?? 0,
			lastClosed?.low ?? 0,
			lastClosed?.close ?? 0,
			lastClosed?.volume ?? 0,
			lastDisplay?.time ?? 0,
			lastDisplay?.high ?? 0,
			lastDisplay?.low ?? 0,
			lastDisplay?.close ?? 0,
			lastDisplay?.volume ?? 0,
			...[
				'vwap',
				'upperBand',
				'lowerBand',
				'innerUpperBand',
				'innerLowerBand',
				'bandTime',
				'bandSessionStart',
				'perpDelta',
				'spotDelta',
				'deltaComplete'
			].map((field) => lastClosed?.[field] ?? '')
		].join(':');
		if (cacheKey !== this.cacheKey) {
			this.cacheKey = cacheKey;
			this.signals = calculateIndependentVwapSignals(bars, closedCount, options);
		}
		return this.signals;
	}

	render(ctx, bars, timeScale, priceScale, panel, plotWidth, options = {}) {
		if (!bars?.length || !timeScale || !priceScale) return;
		const signals = this.calculate(bars, options);
		if (!signals) return;

		const visible = timeScale.getVisibleData();
		const fromIndex = Math.max(0, (visible?.fromIndex ?? 0) - 1);
		const toIndex = Math.min(bars.length - 1, visible?.toIndex ?? bars.length - 1);

		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, plotWidth, panel.height);
		ctx.clip();

		this.renderSeries(
			ctx,
			signals.redVwap,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			SELL_COLOR,
			signals.redAnchors
		);
		this.renderSeries(
			ctx,
			signals.tealVwap,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			BUY_COLOR,
			signals.tealAnchors
		);
		this.renderMarkers(
			ctx,
			signals.redAnchors,
			bars,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			SELL_COLOR,
			'red'
		);
		this.renderMarkers(
			ctx,
			signals.tealAnchors,
			bars,
			fromIndex,
			toIndex,
			timeScale,
			priceScale,
			panel,
			BUY_COLOR,
			'teal'
		);

		ctx.restore();
	}

	renderSeries(ctx, values, fromIndex, toIndex, timeScale, priceScale, panel, color, anchors = []) {
		const resets = new Set(anchors.map((anchor) => anchor.index));
		ctx.strokeStyle = color;
		ctx.lineWidth = 1.6;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.beginPath();
		let segmentOpen = false;

		for (let index = fromIndex; index <= toIndex; index++) {
			const value = values[index];
			const x = timeScale.indexToX(index);
			if (!Number.isFinite(value) || !Number.isFinite(x)) {
				segmentOpen = false;
				continue;
			}
			const y = panel.y + priceScale.priceToY(value);
			if (segmentOpen && !resets.has(index)) ctx.lineTo(x, y);
			else {
				ctx.moveTo(x, y);
				segmentOpen = true;
			}
		}
		ctx.stroke();
	}

	renderMarkers(ctx, anchors, bars, fromIndex, toIndex, timeScale, priceScale, panel, color, side) {
		for (const anchor of anchors) {
			if (anchor.initial) continue;
			if (anchor.index < fromIndex || anchor.index > toIndex) continue;
			const bar = bars[anchor.index];
			const x = timeScale.indexToX(anchor.index);
			if (!bar || !Number.isFinite(x)) continue;
			const candleY =
				panel.y + priceScale.priceToY(side === 'red' ? Number(bar.high) : Number(bar.low));
			const y = candleY + (side === 'red' ? -11 : 11);

			ctx.fillStyle = color;
			ctx.shadowColor = color;
			ctx.shadowBlur = 5;
			ctx.beginPath();
			ctx.arc(x, y, 4, 0, Math.PI * 2);
			ctx.fill();
			ctx.shadowBlur = 0;
		}
	}
}
