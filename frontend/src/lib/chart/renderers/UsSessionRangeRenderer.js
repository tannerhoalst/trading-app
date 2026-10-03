import { calculateUsSessionRanges } from '../../indicators/usSessionRange.js';

/** Draw the 09:30–16:00 America/New_York candle range on the main price pane. */
export class UsSessionRangeRenderer {
	constructor(options = {}) {
		this.fillColor = options.fillColor || 'rgba(56, 189, 248, 0.045)';
		this.lineColor = options.lineColor || 'rgba(56, 189, 248, 0.55)';
		this.lineWidth = options.lineWidth || 1;
		this.cacheKey = null;
		this.cachedRanges = [];
	}

	getRanges(bars) {
		if (!Array.isArray(bars) || bars.length === 0) return [];
		const first = bars[0];
		const last = bars[bars.length - 1];
		const nextKey = [bars.length, first?.time, last?.time, last?.high, last?.low].join(':');
		if (nextKey !== this.cacheKey) {
			this.cacheKey = nextKey;
			this.cachedRanges = calculateUsSessionRanges(bars);
		}
		return this.cachedRanges;
	}

	getVisibleGeometry(bars, timeScale, priceScale, panel, plotWidth) {
		const slotWidth = timeScale.getBarTotalWidth();
		return this.getRanges(bars)
			.map((range) => {
				const left = timeScale.indexToX(range.firstIndex) - slotWidth / 2;
				const right = timeScale.indexToX(range.lastIndex) + slotWidth / 2;
				if (right < 0 || left > plotWidth) return null;
				const top = panel.y + priceScale.priceToY(range.high);
				const bottom = panel.y + priceScale.priceToY(range.low);
				if (![left, right, top, bottom].every(Number.isFinite)) return null;
				return { left, right, top, bottom };
			})
			.filter(Boolean);
	}

	renderFill(ctx, bars, timeScale, priceScale, panel, plotWidth) {
		ctx.save();
		ctx.fillStyle = this.fillColor;
		for (const box of this.getVisibleGeometry(bars, timeScale, priceScale, panel, plotWidth)) {
			ctx.fillRect(box.left, box.top, box.right - box.left, Math.max(1, box.bottom - box.top));
		}
		ctx.restore();
	}

	renderOutline(ctx, bars, timeScale, priceScale, panel, plotWidth) {
		ctx.save();
		ctx.strokeStyle = this.lineColor;
		ctx.lineWidth = this.lineWidth;
		ctx.setLineDash([]);
		for (const box of this.getVisibleGeometry(bars, timeScale, priceScale, panel, plotWidth)) {
			ctx.strokeRect(box.left, box.top, box.right - box.left, Math.max(1, box.bottom - box.top));
		}
		ctx.restore();
	}

	clear() {
		this.cacheKey = null;
		this.cachedRanges = [];
	}
}
