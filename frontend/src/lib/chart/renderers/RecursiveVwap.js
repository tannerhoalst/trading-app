import { calculateRecursiveVwaps } from '../../indicators/recursiveVwap.js';
import { calculateAnchoredVwap } from '../../indicators/independentAnchoredVwap.js';
import { SIGNAL_PALETTE, indicatorColorWithOpacity } from '../../shared/indicatorPalette.js';

export class RecursiveVwapRenderer {
	constructor() {
		this.cacheKey = null;
		this.result = null;
	}
	calculate(bars, { revision } = {}) {
		const barCount = Math.max(0, bars.length - 1); // The last displayed candle is still forming.
		const key = revision === undefined ? null : `${revision}:${barCount}:${bars[0]?.time}`;
		if (key === null || key !== this.cacheKey || !this.result) {
			this.result = calculateRecursiveVwaps(bars, { barCount });
			this.cacheKey = key;
		}
		return this.result;
	}
	render(ctx, bars, timeScale, priceScale, panel, plotWidth, options = {}) {
		if (!bars.length) return;
		const { segments, cumulative } = this.calculate(bars, options);
		const visible = timeScale.getVisibleData();
		const from = Math.max(0, (visible?.fromIndex ?? 0) - 1);
		const to = Math.min(bars.length - 1, (visible?.toIndex ?? bars.length - 1) + 1);
		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, plotWidth, panel.height);
		ctx.clip();
		ctx.setLineDash([]);
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		for (const segment of segments) {
			const start = Math.max(from, segment.anchorIndex),
				end = Math.min(to, segment.endIndex);
			if (start > end) continue;
			ctx.strokeStyle = indicatorColorWithOpacity(
				segment.side === 'red' ? SIGNAL_PALETTE.red : SIGNAL_PALETTE.cyan,
				SIGNAL_PALETTE.opacity
			);
			ctx.lineWidth = segment.depth === 0 ? 1.6 : 1;
			ctx.beginPath();
			let open = false;
			for (let i = start; i <= end; i++) {
				const value = calculateAnchoredVwap(cumulative, segment.side, segment.anchorIndex, i);
				const x = timeScale.indexToX(i),
					y = panel.y + priceScale.priceToY(value);
				if (!Number.isFinite(value) || !Number.isFinite(x) || !Number.isFinite(y)) {
					open = false;
					continue;
				}
				if (open) ctx.lineTo(x, y);
				else ctx.moveTo(x, y);
				open = true;
			}
			ctx.stroke();
		}
		ctx.restore();
	}
}
