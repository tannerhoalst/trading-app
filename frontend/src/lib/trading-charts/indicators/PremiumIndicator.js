/**
 * Causal percentile oscillator for Binance BTCUSDT perpetual versus Bitstamp BTC/USD spot.
 */

import { IndicatorRenderer } from '../IndicatorRenderer.js';
import { formatBasisPoints } from '../../utils/premium.js';

const AXIS_SCORES = [1, 0.5, 0, -0.5, -1];

export class PremiumIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'custom',
			field: 'premium',
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			...options
		});

		this.name = 'USD Premium';
		this.lineColor = options.lineColor || '#7dd3fc';
		this.valueBoxColor = options.valueBoxColor || '#115e59';
		this.valueBoxTextColor = options.valueBoxTextColor || '#ffffff';
		this.windowMinutes = 7200;
		this.minimumSamples = 20;
	}

	setRange(range) {
		const windowMinutes = Number(range?.window_minutes ?? range?.windowMinutes);
		const minimumSamples = Number(range?.minimum_samples ?? range?.minimumSamples);
		if (Number.isFinite(windowMinutes) && windowMinutes > 0) this.windowMinutes = windowMinutes;
		if (Number.isFinite(minimumSamples) && minimumSamples > 1) {
			this.minimumSamples = minimumSamples;
		}
	}

	valueToY(score, y, height, verticalPadding = 5) {
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		return y + verticalPadding + ((1 - score) / 2) * plotHeight;
	}

	getCursorReadout(localY, height, verticalPadding = 5) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) {
			return null;
		}
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const plotY = Math.max(0, Math.min(plotHeight, localY - verticalPadding));
		const score = 1 - (plotY / plotHeight) * 2;
		const percentile = ((score + 1) / 2) * 100;
		return {
			value: percentile,
			text: `pct ${percentile.toFixed(0)}`
		};
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);

		const chartWidth = width - (this.showYAxis ? this.yAxisWidth : 0);
		this.renderGuides(ctx, x, y, chartWidth, height);

		const visible = this.timeScale?.getVisibleData();
		if (this.dataSeries && visible?.data?.length) {
			this.renderLine(ctx, x, y, chartWidth, height, visible);
		}

		if (this.showYAxis) {
			this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height);
		}
	}

	renderGuides(ctx, x, y, width, height) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();

		for (const score of [0.5, 0, -0.5]) {
			ctx.strokeStyle = score === 0 ? 'rgba(148, 163, 184, 0.34)' : 'rgba(148, 163, 184, 0.12)';
			ctx.lineWidth = 1;
			ctx.setLineDash(score === 0 ? [3, 3] : [2, 5]);
			const lineY = this.valueToY(score, y, height);
			ctx.beginPath();
			ctx.moveTo(x, lineY);
			ctx.lineTo(x + width, lineY);
			ctx.stroke();
		}

		ctx.setLineDash([]);
		ctx.restore();
	}

	renderLine(ctx, x, y, chartWidth, height, visible) {
		const points = [];

		for (let index = 0; index < visible.data.length; index++) {
			const bar = visible.data[index];
			const normalizedScore = this.scoreForBar(bar);
			if (normalizedScore === null) {
				points.push(null);
				continue;
			}

			const dataIndex = (visible.fromIndex ?? 0) + index;
			const pointX = this.timeScale.indexToX(dataIndex);
			if (!Number.isFinite(pointX)) {
				points.push(null);
				continue;
			}

			points.push({
				x: pointX,
				y: this.valueToY(normalizedScore, y, height)
			});
		}

		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();

		this.strokeSegments(ctx, points, 'rgba(125, 211, 252, 0.16)', 4);
		this.strokeSegments(ctx, points, this.lineColor, 1.5);

		const latest = [...points].reverse().find(Boolean);
		if (latest) {
			ctx.fillStyle = this.lineColor;
			ctx.beginPath();
			ctx.arc(latest.x, latest.y, 2.5, 0, Math.PI * 2);
			ctx.fill();
		}

		ctx.restore();
	}

	strokeSegments(ctx, points, color, lineWidth) {
		ctx.strokeStyle = color;
		ctx.lineWidth = lineWidth;
		ctx.lineJoin = 'round';
		ctx.lineCap = 'round';
		ctx.beginPath();

		let segmentOpen = false;
		for (const point of points) {
			if (!point) {
				segmentOpen = false;
				continue;
			}
			if (!segmentOpen) {
				ctx.moveTo(point.x, point.y);
				segmentOpen = true;
			} else {
				ctx.lineTo(point.x, point.y);
			}
		}
		ctx.stroke();
	}

	renderYAxis(ctx, x, y, width, height) {
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x, y, width, height);
		ctx.fillStyle = '#666';
		ctx.font = '10px monospace';
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';

		for (const score of AXIS_SCORES) {
			const labelY = this.valueToY(score, y, height);
			const label = `${Math.round(((score + 1) / 2) * 100)}%`;
			ctx.fillText(label, x + width - 5, labelY);
		}

		const latestBar = this.findLatestPremiumBar();
		const normalizedScore = this.scoreForBar(latestBar);
		if (normalizedScore === null) return;

		const basisPoints = latestBar.premium;
		const boxHeight = 28;
		const triangleSize = 6;
		const desiredY = this.valueToY(normalizedScore, y, height);
		const boxY = Math.max(y, Math.min(y + height - boxHeight, desiredY - boxHeight / 2));
		const pointerY = Math.max(boxY + 4, Math.min(boxY + boxHeight - 4, desiredY));

		ctx.fillStyle = this.valueBoxColor;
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
		ctx.fillText(formatBasisPoints(basisPoints), x + width / 2 + triangleSize / 2, boxY + 9);
		ctx.fillStyle = 'rgba(255, 255, 255, 0.72)';
		ctx.font = '9px monospace';
		const percentile = ((normalizedScore + 1) / 2) * 100;
		const scoreText = `pct ${percentile.toFixed(0)}`;
		ctx.fillText(scoreText, x + width / 2 + triangleSize / 2, boxY + 20);
	}

	scoreForBar(bar) {
		if (!bar || bar.premium === null || bar.premium === undefined) return null;
		const score = Number(bar.premiumScore);
		if (!Number.isFinite(score)) return null;
		return Math.max(-1, Math.min(1, score));
	}

	findLatestPremiumBar() {
		const bars = this.dataSeries?.data || [];
		for (let index = bars.length - 1; index >= 0; index--) {
			if (this.scoreForBar(bars[index]) !== null) return bars[index];
		}
		return null;
	}
}
