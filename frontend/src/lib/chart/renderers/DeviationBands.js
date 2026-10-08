import { CHART_FONT_FAMILY } from './axisStyle.js';
const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
// Matches the backend's configured Monday 13:30 UTC reset until its profile arrives.
const DEFAULT_SESSION_ANCHOR = Date.UTC(1970, 0, 5, 13, 30);
const BAND_FIELDS = ['outer_upper', 'inner_upper', 'inner_lower', 'outer_lower'];
const validPrice = (value) => Number.isFinite(value) && value > 0;

export class DeviationBands {
	constructor(options = {}) {
		this.lineColor = options.lineColor || '#333';
		this.lineWidth = options.lineWidth || 1;
		this.sessionAnchor = options.sessionAnchor ?? DEFAULT_SESSION_ANCHOR;
	}

	sessionFor(band) {
		return Math.floor(((band.bandTime ?? band.time) - this.sessionAnchor) / WEEK_MS);
	}

	/** Draw separate paths for each weekly session and break at missing observations. */
	render(ctx, bands, xMapper, yMapper) {
		if (!bands?.length) return;
		ctx.save();
		ctx.strokeStyle = this.lineColor;
		ctx.lineWidth = this.lineWidth;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		for (const field of ['vwap', ...BAND_FIELDS]) {
			let previousSession = null;
			ctx.beginPath();
			for (const band of bands) {
				const session = this.sessionFor(band);
				const x = xMapper(band.time);
				const y = validPrice(band[field]) ? yMapper(band[field]) : NaN;
				if (!validPrice(band.vwap) || !Number.isFinite(x) || !Number.isFinite(y)) {
					previousSession = null;
					continue;
				}
				if (session !== previousSession) ctx.moveTo(x, y);
				else ctx.lineTo(x, y);
				previousSession = session;
			}
			ctx.stroke();
		}
		ctx.restore();
	}

	/** The guide follows the latest candle, including while the viewport pans or zooms. */
	renderLabels(ctx, latest, guideX, yMapper, panel, chartWidth) {
		if (!validPrice(latest?.vwap) || !Number.isFinite(guideX) || guideX < 0 || guideX >= chartWidth)
			return;
		ctx.save();
		ctx.beginPath();
		ctx.rect(0, panel.y, chartWidth, panel.height);
		ctx.clip();
		if (validPrice(latest.outer_upper) && validPrice(latest.outer_lower)) {
			ctx.strokeStyle = this.lineColor;
			ctx.lineWidth = this.lineWidth;
			ctx.beginPath();
			ctx.moveTo(guideX, yMapper(latest.outer_upper));
			ctx.lineTo(guideX, yMapper(latest.outer_lower));
			ctx.stroke();
		}
		ctx.font = `11px ${CHART_FONT_FAMILY}`;
		ctx.textAlign = 'left';
		ctx.textBaseline = 'middle';
		ctx.fillStyle = '#aaa';
		for (const field of BAND_FIELDS) {
			if (!validPrice(latest[field])) continue;
			const percent = ((latest[field] - latest.vwap) / latest.vwap) * 100;
			ctx.fillText(`${percent.toFixed(2)}%`, guideX + 6, yMapper(latest[field]));
		}
		ctx.restore();
	}
}
