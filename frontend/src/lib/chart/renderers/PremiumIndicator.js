import { CHART_FONT_FAMILY, axisLabelCenter, drawAxisSeparator } from './axisStyle.js';
import { IndicatorRenderer } from './IndicatorRenderer.js';
import { AXIS_VALUE_LABEL_HEIGHT, drawAxisValueLabel } from './AxisValueLabel.js';
import { generateInteriorTicks, selectSpacedAxisLabels } from '../core/axisTicks.js';
import { renderPremiumArea } from './PremiumArea.js';
import { continuousPremium } from '../../indicators/premium.js';

const AXIS_STEPS = 4;
const VERTICAL_PADDING = 5;

export function premiumPercentRange(basisPointValues) {
	const percentages = basisPointValues
		.map((value) => (value === null || value === undefined ? NaN : value / 100))
		.filter((value) => Number.isFinite(value));
	if (percentages.length === 0) return { min: -0.01, max: 0.01 };

	// Keep the fill's true zero baseline visible, including in one-sided markets.
	const min = Math.min(0, ...percentages);
	const max = Math.max(0, ...percentages);
	if (min === max) {
		const padding = Math.max(0.0001, Math.abs(min) * 0.01);
		return { min: min - padding, max: max + padding };
	}
	return { min, max };
}

/** White line with a signed, subtle area fill between the curve and zero. */
export class PremiumIndicator extends IndicatorRenderer {
	constructor(options = {}) {
		super({
			type: 'custom',
			field: 'premiumIndex',
			showYAxis: true,
			yAxisWidth: options.rightMargin || 80,
			...options
		});
		this.name = 'Premium Index';
		this.color = '#ffffff';
		this.minPercent = -0.01;
		this.maxPercent = 0.01;
	}

	readBasisPoints(bar) {
		return Number.isFinite(bar?.premiumIndex) ? bar.premiumIndex * 10000 : null;
	}

	getLabel() {
		return this.name;
	}

	formatDisplayValue(value) {
		return `${value > 0 ? '+' : ''}${(value * 100).toFixed(4)}%`;
	}

	formatAxisValue(percent) {
		return this.formatDisplayValue(percent / 100);
	}

	updateRange(basisPointValues) {
		const range = premiumPercentRange(basisPointValues);
		this.minPercent = range.min;
		this.maxPercent = range.max;
	}

	percentToPaneY(value, y, height, verticalPadding = VERTICAL_PADDING) {
		const range = this.maxPercent - this.minPercent;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		if (!Number.isFinite(value) || range <= 0) return y + verticalPadding + plotHeight / 2;
		return y + verticalPadding + ((this.maxPercent - value) / range) * plotHeight;
	}

	paneYToPercent(localY, height, verticalPadding = VERTICAL_PADDING) {
		if (!Number.isFinite(localY) || !Number.isFinite(height) || height <= 0) return null;
		const plotHeight = Math.max(1, height - verticalPadding * 2);
		const plotY = Math.max(0, Math.min(plotHeight, localY - verticalPadding));
		return this.maxPercent - (plotY / plotHeight) * (this.maxPercent - this.minPercent);
	}

	getCursorReadout(localY, height) {
		const value = this.paneYToPercent(localY, height);
		return Number.isFinite(value) ? { value, text: this.formatAxisValue(value) } : null;
	}

	axisValues() {
		const values = new Set([this.minPercent, this.maxPercent]);
		for (let step = 1; step < AXIS_STEPS; step++) {
			values.add(this.minPercent + ((this.maxPercent - this.minPercent) * step) / AXIS_STEPS);
		}
		return [...values].sort((left, right) => left - right);
	}

	render(ctx, x, y, width, height) {
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		const chartWidth = width - this.yAxisWidth;
		const visible = this.timeScale?.getVisibleData();
		const bars = this.visiblePremiumBars(visible);
		this.updateRange(bars.map((bar) => bar.basisPoints));
		renderPremiumArea(ctx, this, x, y, chartWidth, height, bars);
		this.renderPremiumLine(ctx, x, y, chartWidth, height, bars);
		this.renderYAxis(ctx, x + chartWidth, y, this.yAxisWidth, height, bars);
	}

	visiblePremiumBars(visible) {
		if (!visible?.data?.length || !this.timeScale) return [];
		const fromIndex = visible.fromIndex ?? 0;
		const bars = [];
		for (let offset = 0; offset < visible.data.length; offset++) {
			const basisPoints = this.readBasisPoints(visible.data[offset]);
			const x = this.timeScale.indexToX(fromIndex + offset);
			if (basisPoints === null || !Number.isFinite(x)) continue;
			bars.push({
				venues: visible.data[offset].premiumVenues ?? 0,
				coverageChanged: visible.data[offset].premiumCoverageChanged === true,
				time: visible.data[offset].time,
				interval: visible.data[offset].premiumIntervalMs ?? 60_000,
				index: fromIndex + offset,
				basisPoints,
				percent: basisPoints / 100,
				x,
				isLast: offset === visible.data.length - 1
			});
		}
		return bars;
	}

	renderPremiumLine(ctx, x, y, chartWidth, height, bars) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, chartWidth, height);
		ctx.clip();
		// One physical pixel at any display density.
		ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
		ctx.lineJoin = 'round';
		ctx.strokeStyle = this.color;
		const segment = (fromX, fromY, toX, toY) => {
			ctx.beginPath();
			ctx.moveTo(fromX, fromY);
			ctx.lineTo(toX, toY);
			ctx.stroke();
		};
		for (let i = 1; i < bars.length; i++) {
			const previous = bars[i - 1];
			const current = bars[i];
			// Missing premium observations break the trace.
			if (!continuousPremium(previous, current)) continue;
			const previousY = this.percentToPaneY(previous.percent, y, height);
			const currentY = this.percentToPaneY(current.percent, y, height);
			segment(previous.x, previousY, current.x, currentY);
		}
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		if (height <= 0) return;
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		ctx.fillStyle = '#000';
		ctx.fillRect(x, y, width, height);
		drawAxisSeparator(ctx, x, y, height);
		ctx.fillStyle = '#ffffff';
		ctx.font = `11px ${CHART_FONT_FAMILY}`;
		ctx.textAlign = 'center';
		ctx.textBaseline = 'middle';
		const latest = bars.at(-1)?.isLast === false ? null : bars.at(-1);
		const desiredY = latest ? this.percentToPaneY(latest.percent, y, height) : null;
		const boxY = Number.isFinite(desiredY)
			? Math.max(
					y,
					Math.min(y + height - AXIS_VALUE_LABEL_HEIGHT, desiredY - AXIS_VALUE_LABEL_HEIGHT / 2)
				)
			: null;
		const labels = selectSpacedAxisLabels(
			generateInteriorTicks(this.minPercent, this.maxPercent, 5).map((value) => ({
				value,
				y: this.percentToPaneY(value, y, height)
			})),
			{
				top: y,
				bottom: y + height,
				blockedRanges: Number.isFinite(boxY)
					? [{ min: boxY - 7, max: boxY + AXIS_VALUE_LABEL_HEIGHT + 7 }]
					: []
			}
		);
		for (const label of labels) {
			ctx.fillText(this.formatAxisValue(label.value), axisLabelCenter(x, width), label.y);
		}

		if (latest && Number.isFinite(boxY)) {
			drawAxisValueLabel(ctx, {
				x,
				y: boxY,
				width,
				text: this.formatAxisValue(latest.percent),
				color: this.valueBoxColor
			});
		}
		ctx.restore();
	}
}
