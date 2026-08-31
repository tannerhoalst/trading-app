import { IndicatorRenderer } from '../IndicatorRenderer.js';
import { selectSpacedAxisLabels } from '../../utils/axisTicks.js';

const AXIS_FRACTIONS = [0, 0.25, 0.5, 0.75, 1];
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

export function cvdRange(values) {
	const finiteValues = values
		.filter((value) => value !== null && value !== undefined && value !== '')
		.map(Number)
		.filter(Number.isFinite);
	if (finiteValues.length === 0) return { min: -1, max: 1 };
	const magnitude = Math.max(1, ...finiteValues.map(Math.abs));
	return { min: -magnitude, max: magnitude };
}

export function isCvdRising(value, previousValue = null) {
	return previousValue === null ? value >= 0 : value >= previousValue;
}

/** A zero-centered cumulative histogram with a direction-colored trace. */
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
		this.currentMin = this.fixedRange ? -this.fixedRange : -1;
		this.currentMax = this.fixedRange || 1;
	}

	formatDisplayValue(value) {
		return this.decimalValues ? signedDecimal(value) : compactQuoteNotional(value);
	}

	valueToPaneY(value, y, height, verticalPadding = 5) {
		const range = Math.max(Number.EPSILON, this.currentMax - this.currentMin);
		const normalized = Math.max(0, Math.min(1, (this.currentMax - value) / range));
		return y + verticalPadding + normalized * (height - verticalPadding * 2);
	}

	getCursorReadout(localY, height, verticalPadding = 5) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) return null;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const normalized = Math.max(0, Math.min(plotHeight, localY - verticalPadding)) / plotHeight;
		const value = this.currentMax - normalized * (this.currentMax - this.currentMin);
		return { value, text: this.formatDisplayValue(value) };
	}

	updateRange(values) {
		if (this.fixedRange) {
			this.currentMin = -this.fixedRange;
			this.currentMax = this.fixedRange;
			return;
		}
		const range = cvdRange(values);
		this.currentMin = range.min;
		this.currentMax = range.max;
	}

	axisValues() {
		const values = AXIS_FRACTIONS.map(
			(fraction) => this.currentMin + (this.currentMax - this.currentMin) * fraction
		);
		if (this.currentMin < 0 && this.currentMax > 0) values.push(0);
		return values.sort((left, right) => left - right);
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		const chartWidth = width - this.yAxisWidth;
		const visible = this.timeScale?.getVisibleData();
		const values = (visible?.data || [])
			.map((bar) => finiteFieldValue(bar, this.field))
			.filter(Number.isFinite);
		this.updateRange(values);
		this.renderGuides(ctx, x, y, chartWidth, height);
		if (visible?.data?.length) this.renderValues(ctx, x, y, chartWidth, height, visible);
		this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, visible?.data || []);
	}

	renderGuides(ctx, x, y, width, height) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		for (const value of this.axisValues()) {
			const isZero = Math.abs(value) < Number.EPSILON;
			ctx.strokeStyle = isZero ? 'rgba(148, 163, 184, 0.34)' : 'rgba(148, 163, 184, 0.11)';
			ctx.lineWidth = 1;
			ctx.setLineDash(isZero ? [3, 3] : [2, 5]);
			const guideY = this.valueToPaneY(value, y, height);
			ctx.beginPath();
			ctx.moveTo(x, guideY);
			ctx.lineTo(x + width, guideY);
			ctx.stroke();
		}
		ctx.restore();
	}

	renderValues(ctx, x, y, chartWidth, height, visible) {
		const fromIndex = visible.fromIndex ?? 0;
		const zeroY = this.valueToPaneY(0, y, height);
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
			points.push({ x: pointX, y: pointY, value });
		}
		for (let index = 0; index < points.length; index++) {
			const point = points[index];
			if (!point) continue;
			const previous = index > 0 ? points[index - 1] : null;
			const isRising = isCvdRising(point.value, previous?.value ?? null);
			const magnitude = Math.min(1, Math.abs(point.value) / Math.max(1, Math.abs(this.currentMax)));
			ctx.fillStyle = isRising
				? `rgba(34, 211, 238, ${0.16 + magnitude * 0.68})`
				: `rgba(239, 68, 68, ${0.16 + magnitude * 0.68})`;
			ctx.fillRect(
				point.x - barWidth / 2,
				Math.min(zeroY, point.y),
				barWidth,
				Math.max(1, Math.abs(point.y - zeroY))
			);
		}
		ctx.lineWidth = 1.6;
		for (let index = 1; index < points.length; index++) {
			const previous = points[index - 1];
			const current = points[index];
			if (!previous || !current) {
				continue;
			}
			ctx.strokeStyle = isCvdRising(current.value, previous.value)
				? 'rgba(34, 211, 238, 0.92)'
				: 'rgba(239, 68, 68, 0.92)';
			ctx.beginPath();
			ctx.moveTo(previous.x, previous.y);
			ctx.lineTo(current.x, current.y);
			ctx.stroke();
		}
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
			this.axisValues().map((axisValue) => ({
				value: axisValue,
				y: this.valueToPaneY(axisValue, y, height)
			})),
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
		const lastIndex = bars.lastIndexOf(last);
		const previous = [...bars.slice(0, lastIndex)]
			.reverse()
			.find((bar) => finiteFieldValue(bar, this.field) !== null);
		const previousValue = previous ? finiteFieldValue(previous, this.field) : null;
		const isRising = isCvdRising(value, previousValue);
		ctx.fillStyle = isRising ? this.valueBoxColor : '#991b1b';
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
		this.name = 'Aggregate Perpetual CVD (weekly cumulative)';
	}
}

export class SpotCvdIndicator extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ field: 'spotCvd', ...options });
		this.name = 'Aggregate Spot CVD (weekly cumulative)';
	}
}
