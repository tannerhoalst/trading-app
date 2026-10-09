import {
	calculateIndependentVwapSignals,
	MACRO_CVD_WINDOW_BARS
} from '../../indicators/independentAnchoredVwap.js';
import { CHART_FONT_FAMILY } from './axisStyle.js';
import { SIGNAL_PALETTE, indicatorColorWithOpacity } from '../../shared/indicatorPalette.js';

const HIGH_COLOR = SIGNAL_PALETTE.red;
const LOW_COLOR = SIGNAL_PALETTE.cyan;

// Keep room for both scale labels when a candle is near the panel's top/bottom.
function markerBaseY(y, panel) {
	const padding = Math.min(64, panel.height / 2);
	return Math.max(panel.y + padding, Math.min(panel.y + panel.height - padding, y));
}

export class IndependentAnchoredVwapRenderer {
	constructor({
		windowBars = MACRO_CVD_WINDOW_BARS,
		scaleLabel = '',
		lineWidth = 1.6,
		lineDash = [],
		markerOffset = 11
	} = {}) {
		this.windowBars = windowBars;
		this.scaleLabel = scaleLabel;
		this.lineWidth = lineWidth;
		this.lineDash = lineDash;
		this.markerOffset = markerOffset;
		this.cacheKey = null;
		this.signals = null;
	}

	calculate(bars, options = {}) {
		// Closed candles commit anchors; the final candle has a separate, reversible live preview.
		const closedCount = Math.max(0, bars.length - 1);
		const first = bars[0];
		const lastClosed = bars[closedCount - 1];
		const lastDisplay = bars[bars.length - 1];
		const cacheKey = [
			this.windowBars,
			options.revision ?? '',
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
			...['perpDelta', 'spotDelta', 'deltaComplete'].flatMap((field) => [
				lastClosed?.[field] ?? '',
				lastDisplay?.[field] ?? ''
			])
		].join(':');
		if (cacheKey !== this.cacheKey) {
			this.cacheKey = cacheKey;
			this.signals = calculateIndependentVwapSignals(bars, closedCount, this.windowBars);
		}
		return this.signals;
	}

	render(ctx, bars, timeScale, priceScale, panel, plotWidth, options = {}) {
		if (!bars?.length || !timeScale || !priceScale) return;
		const signals = this.calculate(bars, options);
		if (!signals) return;
		const scaleLabel = options.scaleLabel ?? this.scaleLabel;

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
			HIGH_COLOR,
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
			LOW_COLOR,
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
			HIGH_COLOR,
			'red',
			scaleLabel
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
			LOW_COLOR,
			'teal',
			scaleLabel
		);
		for (const preview of signals.livePreviews) {
			const color = preview.side === 'red' ? HIGH_COLOR : LOW_COLOR;
			ctx.save();
			ctx.globalAlpha = 0.75;
			ctx.setLineDash([4, 4]);
			this.renderSeries(
				ctx,
				preview.values,
				fromIndex,
				toIndex,
				timeScale,
				priceScale,
				panel,
				color,
				[],
				[4, 4]
			);
			ctx.restore();
			this.renderSignalMarker(
				ctx,
				preview.signalIndex,
				bars,
				fromIndex,
				toIndex,
				timeScale,
				priceScale,
				panel,
				color,
				preview.side,
				preview.status,
				plotWidth,
				scaleLabel
			);
		}
		if (options.showEntries) {
			for (const entry of [...signals.entries, ...signals.liveEntries]) {
				this.renderEntry(
					ctx,
					entry,
					bars,
					fromIndex,
					toIndex,
					timeScale,
					priceScale,
					panel,
					plotWidth,
					scaleLabel
				);
			}
		}

		ctx.restore();
	}

	renderSeries(
		ctx,
		values,
		fromIndex,
		toIndex,
		timeScale,
		priceScale,
		panel,
		color,
		anchors = [],
		lineDash = this.lineDash
	) {
		const resets = new Set(anchors.map((anchor) => anchor.index));
		ctx.strokeStyle = indicatorColorWithOpacity(color, SIGNAL_PALETTE.opacity);
		ctx.lineWidth = this.lineWidth;
		ctx.setLineDash?.(lineDash);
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

	renderMarkers(
		ctx,
		anchors,
		bars,
		fromIndex,
		toIndex,
		timeScale,
		priceScale,
		panel,
		color,
		side,
		scaleLabel = this.scaleLabel
	) {
		for (const anchor of anchors) {
			if (anchor.initial) continue;
			// A CVD breakout anchors on its own candle; no backdated price extreme.
			this.renderSignalMarker(
				ctx,
				anchor.confirmedIndex,
				bars,
				fromIndex,
				toIndex,
				timeScale,
				priceScale,
				panel,
				color,
				side,
				'confirmed',
				Infinity,
				scaleLabel
			);
		}
	}

	renderSignalMarker(
		ctx,
		index,
		bars,
		fromIndex,
		toIndex,
		timeScale,
		priceScale,
		panel,
		color,
		side,
		status,
		plotWidth = Infinity,
		scaleLabel = this.scaleLabel
	) {
		if (index < fromIndex || index > toIndex || !bars[index]) return;
		const x = timeScale.indexToX(index);
		if (!Number.isFinite(x)) return;
		const red = side === 'red';
		const candleY = markerBaseY(
			panel.y + priceScale.priceToY(red ? bars[index].high : bars[index].low),
			panel
		);
		const direction = red ? -1 : 1;
		const y = candleY + direction * this.markerOffset;
		ctx.save();
		ctx.strokeStyle = color;
		ctx.fillStyle = color;
		ctx.lineWidth = 1.5;
		ctx.setLineDash([]);
		ctx.beginPath();
		ctx.arc(x, y, this.lineWidth < 1.6 ? 3 : 4, 0, Math.PI * 2);
		if (status === 'confirmed') {
			ctx.fill();
			ctx.restore();
			return;
		}
		ctx.stroke();
		ctx.font = `10px ${CHART_FONT_FAMILY}`;
		ctx.textAlign = 'center';
		ctx.textBaseline = red ? 'bottom' : 'top';
		const label = `${scaleLabel ? scaleLabel + ' ' : ''}CVD ${red ? 'HIGH' : 'LOW'} · LIVE`;
		const halfWidth = ctx.measureText(label).width / 2;
		const labelX = Math.max(halfWidth + 2, Math.min(plotWidth - halfWidth - 2, x));
		ctx.fillText(label, labelX, y + direction * 7);
		ctx.restore();
	}

	renderEntry(
		ctx,
		entry,
		bars,
		fromIndex,
		toIndex,
		timeScale,
		priceScale,
		panel,
		plotWidth,
		scaleLabel,
		showLabel = true
	) {
		if (entry.index < fromIndex || entry.index > toIndex) return;
		const bar = bars[entry.index];
		const buy = entry.direction === 'buy';
		const direction = buy ? 1 : -1;
		const x = timeScale.indexToX(entry.index);
		const y =
			markerBaseY(panel.y + priceScale.priceToY(buy ? bar.low : bar.high), panel) +
			direction * (this.markerOffset + 8);
		const label = `${scaleLabel} ${buy ? 'BUY' : 'SELL'} SETUP${entry.status === 'live' ? ' · LIVE' : ''}`;
		ctx.save();
		ctx.fillStyle = buy ? LOW_COLOR : HIGH_COLOR;
		ctx.strokeStyle = ctx.fillStyle;
		ctx.setLineDash([]);
		ctx.lineWidth = 1;
		ctx.beginPath();
		ctx.moveTo(x, y - direction * 4);
		ctx.lineTo(x - 4, y + direction * 3);
		ctx.lineTo(x + 4, y + direction * 3);
		ctx.closePath();
		if (entry.status === 'live') ctx.stroke();
		else ctx.fill();
		ctx.font = `10px ${CHART_FONT_FAMILY}`;
		ctx.textAlign = 'center';
		ctx.textBaseline = buy ? 'top' : 'bottom';
		const halfWidth = ctx.measureText(label).width / 2;
		const labelX = Math.max(halfWidth + 2, Math.min(plotWidth - halfWidth - 2, x));
		if (showLabel) ctx.fillText(label, labelX, y + direction * 7);
		ctx.restore();
	}
}
