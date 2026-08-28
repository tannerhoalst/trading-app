import { IndicatorRenderer } from '../IndicatorRenderer.js';
import { selectSpacedAxisLabels } from '../../utils/axisTicks.js';

const AXIS_SCORES = [1, 0.5, 0, -0.5, -1];
const compactFormatter = new Intl.NumberFormat('en-US', {
	notation: 'compact',
	maximumFractionDigits: 1
});

function signedDecimal(value) {
	return `${value > 0 ? '+' : ''}${value.toFixed(3)}`;
}

function compactQuoteNotional(value) {
	return compactFormatter.format(value);
}

function finiteFieldValue(bar, field) {
	const rawValue = bar?.[field];
	if (rawValue === null || rawValue === undefined || rawValue === '') return null;
	const value = Number(rawValue);
	return Number.isFinite(value) ? value : null;
}

/** A zero-centered red/teal histogram with a continuous white trace. */
export class SignedFlowIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'custom',
			field: options.field,
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			...options
		});
		this.fixedRange = options.fixedRange ?? null;
		this.decimalValues = options.decimalValues ?? false;
		this.valueBoxColor = options.valueBoxColor || '#155e75';
		this.valueBoxTextColor = '#ffffff';
		this.currentRange = this.fixedRange || 1;
	}

	formatDisplayValue(value) {
		return this.decimalValues ? signedDecimal(value) : compactQuoteNotional(value);
	}

	valueToPaneY(value, y, height, verticalPadding = 5) {
		const range = Math.max(Number.EPSILON, this.currentRange);
		const normalized = Math.max(-1, Math.min(1, value / range));
		return y + verticalPadding + ((1 - normalized) / 2) * (height - verticalPadding * 2);
	}

	getCursorReadout(localY, height, verticalPadding = 5) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) return null;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const normalized =
			1 - (Math.max(0, Math.min(plotHeight, localY - verticalPadding)) / plotHeight) * 2;
		const value = normalized * this.currentRange;
		return { value, text: this.formatDisplayValue(value) };
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		const chartWidth = width - this.yAxisWidth;
		const visible = this.timeScale?.getVisibleData();
		const values = (visible?.data || [])
			.map((bar) => finiteFieldValue(bar, this.field))
			.filter(Number.isFinite);
		this.currentRange = this.fixedRange || Math.max(1, ...values.map(Math.abs));
		this.renderGuides(ctx, x, y, chartWidth, height);
		if (visible?.data?.length) this.renderValues(ctx, x, y, chartWidth, height, visible);
		this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, visible?.data || []);
	}

	renderGuides(ctx, x, y, width, height) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (const fraction of [0.5, 0, -0.5]) {
			ctx.strokeStyle = fraction === 0 ? 'rgba(148, 163, 184, 0.34)' : 'rgba(148, 163, 184, 0.11)';
			ctx.lineWidth = 1;
			ctx.setLineDash(fraction === 0 ? [3, 3] : [2, 5]);
			const guideY = this.valueToPaneY(fraction * this.currentRange, y, height);
			ctx.beginPath();
			ctx.moveTo(x, guideY);
			ctx.lineTo(x + width, guideY);
			ctx.stroke();
		}
		ctx.restore();
	}

	renderValues(ctx, x, y, chartWidth, height, visible) {
		const zeroY = this.valueToPaneY(0, y, height);
		const fromIndex = visible.fromIndex ?? 0;
		const barWidth = Math.max(1, Math.min(12, (this.timeScale.getBarWidth?.() || 3) * 0.88));
		const points = [];
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();
		for (let offset = 0; offset < visible.data.length; offset++) {
			const value = finiteFieldValue(visible.data[offset], this.field);
			const pointX = this.timeScale.indexToX(fromIndex + offset);
			if (!Number.isFinite(value) || !Number.isFinite(pointX)) {
				points.push(null);
				continue;
			}
			const pointY = this.valueToPaneY(value, y, height);
			const magnitude = Math.min(1, Math.abs(value) / this.currentRange);
			ctx.fillStyle =
				value >= 0
					? `rgba(34, 211, 238, ${0.16 + magnitude * 0.68})`
					: `rgba(239, 68, 68, ${0.16 + magnitude * 0.68})`;
			ctx.fillRect(
				pointX - barWidth / 2,
				Math.min(zeroY, pointY),
				barWidth,
				Math.max(1, Math.abs(pointY - zeroY))
			);
			points.push({ x: pointX, y: pointY });
		}
		ctx.strokeStyle = 'rgba(255, 255, 255, 0.78)';
		ctx.lineWidth = 1.1;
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
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		ctx.fillStyle = '#0E1013';
		ctx.fillRect(x, y, width, height);
		ctx.fillStyle = '#666';
		ctx.font = '10px monospace';
		ctx.textAlign = 'right';
		ctx.textBaseline = 'middle';
		const last = [...bars].reverse().find((bar) => finiteFieldValue(bar, this.field) !== null);
		const value = last ? finiteFieldValue(last, this.field) : null;
		const desiredY = Number.isFinite(value) ? this.valueToPaneY(value, y, height) : null;
		const boxHeight = 20;
		const boxY = Number.isFinite(desiredY)
			? Math.max(y, Math.min(y + height - boxHeight, desiredY - boxHeight / 2))
			: null;
		const labels = selectSpacedAxisLabels(
			AXIS_SCORES.map((fraction) => {
				const axisValue = fraction * this.currentRange;
				return { value: axisValue, y: this.valueToPaneY(axisValue, y, height) };
			}),
			{
				top: y,
				bottom: y + height,
				blockedRanges: Number.isFinite(boxY) ? [{ min: boxY - 2, max: boxY + boxHeight + 2 }] : []
			}
		);
		for (const label of labels) {
			ctx.fillText(this.formatDisplayValue(label.value), x + width - 5, label.y);
		}

		if (!last || !Number.isFinite(boxY)) return;
		const pointerY = Math.max(boxY + 4, Math.min(boxY + boxHeight - 4, desiredY));
		ctx.fillStyle = value >= 0 ? '#155e75' : '#991b1b';
		ctx.fillRect(x + 6, boxY, width - 6, boxHeight);
		ctx.beginPath();
		ctx.moveTo(x + 6, pointerY - 5);
		ctx.lineTo(x, pointerY);
		ctx.lineTo(x + 6, pointerY + 5);
		ctx.closePath();
		ctx.fill();
		ctx.fillStyle = this.valueBoxTextColor;
		ctx.font = 'bold 10px monospace';
		ctx.textAlign = 'center';
		ctx.fillText(this.formatDisplayValue(value), x + width / 2 + 3, boxY + boxHeight / 2);
	}
}

export class PerpCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ field: 'perpCvd', ...options });
		this.name = 'Aggregate Perpetual CVD';
	}
}

export class SpotCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ field: 'spotCvd', ...options });
		this.name = 'Aggregate Spot CVD';
	}
}
