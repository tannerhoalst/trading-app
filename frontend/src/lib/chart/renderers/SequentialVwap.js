import { calculateSequentialVwaps } from '../../indicators/sequentialVwap.js';
import { SIGNAL_PALETTE, indicatorColorWithOpacity } from '../../shared/indicatorPalette.js';

export class SequentialVwapRenderer {
	constructor() {
		this.cacheKey = null;
		this.result = null;
	}
	calculate(bars, { revision } = {}) {
		const key = revision === undefined ? null : `${revision}:${bars.length}:${bars[0]?.time}`;
		if (key === null || key !== this.cacheKey || !this.result) {
			this.result = calculateSequentialVwaps(bars, {
				closedBarCount: Math.max(0, bars.length - 1)
			});
			this.cacheKey = key;
		}
		return this.result;
	}
	render(ctx, bars, timeScale, priceScale, panel, plotWidth, options = {}) {
		if (!bars.length) return;
		const result = this.calculate(bars, options);
		const visible = timeScale.getVisibleData();
		const from = Math.max(0, (visible?.fromIndex ?? 0) - 1),
			to = Math.min(bars.length - 1, (visible?.toIndex ?? bars.length - 1) + 1);
		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, plotWidth, panel.height);
		ctx.clip();
		ctx.setLineDash([]);
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.lineWidth = 1.6;
		for (const segment of result.segments) {
			if (!segment.visible) continue;
			const start = Math.max(from, segment.anchorIndex),
				end = Math.min(to, segment.endIndex);
			if (start > end) continue;
			const values = segment.side === 'red' ? result.redVwap : result.tealVwap;
			const color = segment.side === 'red' ? SIGNAL_PALETTE.red : SIGNAL_PALETTE.cyan;
			ctx.strokeStyle = indicatorColorWithOpacity(color, SIGNAL_PALETTE.opacity);
			ctx.beginPath();
			let open = false;
			for (let i = start; i <= end; i++) {
				const value = values[i],
					x = timeScale.indexToX(i),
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
		// A single circle represents closing the old anchor and opening its replacement.
		for (const marker of result.markers) {
			if (!marker.visible || marker.index < from || marker.index > to) continue;
			const red = marker.side === 'red';
			const bar = bars[marker.index];
			const x = timeScale.indexToX(marker.index),
				y = panel.y + priceScale.priceToY(red ? bar.high : bar.low) + (red ? -7 : 7);
			if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
			const color = marker.side === 'red' ? SIGNAL_PALETTE.red : SIGNAL_PALETTE.cyan;
			ctx.fillStyle = color;
			ctx.strokeStyle = color;
			ctx.lineWidth = 1.25;
			ctx.beginPath();
			ctx.arc(x, y, 3, 0, Math.PI * 2);
			if (marker.status === 'live') ctx.stroke();
			else ctx.fill();
		}
		ctx.restore();
	}
}
