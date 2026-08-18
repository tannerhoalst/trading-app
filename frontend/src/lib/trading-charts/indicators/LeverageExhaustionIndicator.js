/**
 * Continuous contrarian leverage-exhaustion spectrum.
 *
 * Red identifies an advance accompanied by falling OI (short-covering exhaustion candidate).
 * Blue identifies a decline accompanied by falling OI (long-deleveraging exhaustion candidate).
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';
import { calculateLeverageExhaustion } from '../../utils/leverageExhaustion.js';

const AXIS_SCORES = [1, 0.5, 0, -0.5, -1];
const RED = [239, 68, 68];
const BLUE = [37, 99, 235];

export class LeverageExhaustionIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'custom',
			field: 'leverageExhaustion',
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			...options
		});

		this.name = 'Leverage Exhaustion';
		this.valueBoxColor = options.valueBoxColor || '#1e3a8a';
		this.valueBoxTextColor = options.valueBoxTextColor || '#ffffff';
		this.cachedStructure = null;
		this.cachedSignal = null;
		this.cachedResults = [];
	}

	valueToY(score, y, height, verticalPadding = 5) {
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		return y + verticalPadding + ((1 - score) / 2) * plotHeight;
	}

	getCursorReadout(localY, height, verticalPadding = 5) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) return null;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const plotY = Math.max(0, Math.min(plotHeight, localY - verticalPadding));
		const score = 1 - (plotY / plotHeight) * 2;
		return { value: score, text: `${score >= 0 ? 'R' : 'B'} ${Math.abs(score * 100).toFixed(0)}` };
	}

	resultsForBars(bars) {
		const first = bars[0];
		const penultimate = bars[bars.length - 2];
		const last = bars[bars.length - 1];
		const structure = `${bars.length}:${first?.time ?? ''}:${penultimate?.time ?? ''}:${last?.time ?? ''}`;
		// Quantizing price avoids rebuilding a five-day percentile distribution on every trade tick.
		// OI/liquidation changes and approximately two-basis-point price changes still update it.
		const closeBucket = Number.isFinite(Number(last?.close))
			? Math.round(Math.log(Number(last.close)) * 5000)
			: '';
		const signal = `${closeBucket}:${last?.openInterest ?? ''}:${last?.buyLiquidations ?? ''}:${last?.sellLiquidations ?? ''}:${last?.buyLiquidationEvent ?? ''}:${last?.sellLiquidationEvent ?? ''}`;
		if (structure !== this.cachedStructure || signal !== this.cachedSignal) {
			this.cachedResults = calculateLeverageExhaustion(bars);
			this.cachedStructure = structure;
			this.cachedSignal = signal;
		}
		return this.cachedResults;
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);

		const chartWidth = width - (this.showYAxis ? this.yAxisWidth : 0);
		this.renderGuides(ctx, x, y, chartWidth, height);
		const bars = this.dataSeries?.data || [];
		const visible = this.timeScale?.getVisibleData();
		const results = bars.length ? this.resultsForBars(bars) : [];
		if (visible?.data?.length) this.renderSpectrum(ctx, x, y, chartWidth, height, visible, results);
		if (this.showYAxis) this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, results);
	}

	renderGuides(ctx, x, y, width, height) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (const score of [0.5, 0, -0.5]) {
			ctx.strokeStyle = score === 0 ? 'rgba(148, 163, 184, 0.34)' : 'rgba(148, 163, 184, 0.11)';
			ctx.lineWidth = 1;
			ctx.setLineDash(score === 0 ? [3, 3] : [2, 5]);
			const guideY = this.valueToY(score, y, height);
			ctx.beginPath();
			ctx.moveTo(x, guideY);
			ctx.lineTo(x + width, guideY);
			ctx.stroke();
		}
		ctx.setLineDash([]);
		ctx.restore();
	}

	renderSpectrum(ctx, x, y, chartWidth, height, visible, results) {
		const zeroY = this.valueToY(0, y, height);
		const fromIndex = visible.fromIndex ?? 0;
		const firstX = this.timeScale.indexToX(fromIndex);
		const nextX = this.timeScale.indexToX(fromIndex + 1);
		const barSpacing =
			Number.isFinite(firstX) && Number.isFinite(nextX) ? Math.abs(nextX - firstX) : 3;
		const columnWidth = Math.max(1, Math.min(12, barSpacing * 0.88));
		const linePoints = [];

		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();

		for (let offset = 0; offset < visible.data.length; offset++) {
			const dataIndex = fromIndex + offset;
			const result = results[dataIndex];
			if (!result || !Number.isFinite(result.score)) {
				linePoints.push(null);
				continue;
			}
			const pointX = this.timeScale.indexToX(dataIndex);
			if (!Number.isFinite(pointX)) {
				linePoints.push(null);
				continue;
			}
			const score = Math.max(-1, Math.min(1, result.score));
			const pointY = this.valueToY(score, y, height);
			const magnitude = Math.abs(score);
			const [red, green, blue] = score >= 0 ? RED : BLUE;
			const alpha = 0.1 + 0.78 * magnitude * magnitude;
			ctx.fillStyle = `rgba(${red}, ${green}, ${blue}, ${alpha})`;
			ctx.fillRect(
				pointX - columnWidth / 2,
				Math.min(zeroY, pointY),
				columnWidth,
				Math.abs(pointY - zeroY)
			);
			linePoints.push({ x: pointX, y: pointY });
		}

		this.strokeSegments(ctx, linePoints, 'rgba(255, 255, 255, 0.75)', 1.15);
		ctx.restore();
	}

	strokeSegments(ctx, points, color, lineWidth) {
		ctx.strokeStyle = color;
		ctx.lineWidth = lineWidth;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.beginPath();
		let open = false;
		for (const point of points) {
			if (!point) {
				open = false;
				continue;
			}
			if (open) ctx.lineTo(point.x, point.y);
			else ctx.moveTo(point.x, point.y);
			open = true;
		}
		ctx.stroke();
	}

	renderYAxis(ctx, x, y, width, height, results) {
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x, y, width, height);
		ctx.fillStyle = '#666';
		ctx.font = '10px monospace';
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';
		for (const score of AXIS_SCORES) {
			const prefix = score > 0 ? 'R' : score < 0 ? 'B' : '';
			ctx.fillText(
				`${prefix}${Math.abs(score * 100).toFixed(0)}`,
				x + width - 5,
				this.valueToY(score, y, height)
			);
		}

		let latest = null;
		for (let index = results.length - 1; index >= 0; index--) {
			if (results[index] && Number.isFinite(results[index].score)) {
				latest = results[index];
				break;
			}
		}
		if (!latest) return;

		const score = Math.max(-1, Math.min(1, latest.score));
		const boxHeight = 28;
		const triangleSize = 6;
		const desiredY = this.valueToY(score, y, height);
		const boxY = Math.max(y, Math.min(y + height - boxHeight, desiredY - boxHeight / 2));
		const pointerY = Math.max(boxY + 4, Math.min(boxY + boxHeight - 4, desiredY));
		const color = score >= 0 ? 'rgb(153, 27, 27)' : 'rgb(30, 64, 175)';
		ctx.fillStyle = color;
		ctx.fillRect(x + triangleSize, boxY, width - triangleSize, boxHeight);
		ctx.beginPath();
		ctx.moveTo(x + triangleSize, pointerY - 5);
		ctx.lineTo(x, pointerY);
		ctx.lineTo(x + triangleSize, pointerY + 5);
		ctx.closePath();
		ctx.fill();

		ctx.fillStyle = this.valueBoxTextColor;
		ctx.textAlign = 'center';
		ctx.textBaseline = 'middle';
		ctx.font = '600 10px monospace';
		ctx.fillText(
			`${score >= 0 ? 'RED' : 'BLUE'} ${Math.abs(score * 100).toFixed(0)}`,
			x + width / 2 + triangleSize / 2,
			boxY + 9
		);
		ctx.fillStyle = 'rgba(255, 255, 255, 0.72)';
		ctx.font = '9px monospace';
		const oiPct = latest.oiChange * 100;
		ctx.fillText(
			`OI ${oiPct >= 0 ? '+' : ''}${oiPct.toFixed(2)}%${latest.liquidationConfirmed ? '  LIQ' : ''}`,
			x + width / 2 + triangleSize / 2,
			boxY + 20
		);
	}
}
