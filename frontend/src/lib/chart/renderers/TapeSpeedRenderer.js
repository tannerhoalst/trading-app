import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';
import { formatGroupedInteger } from '../../shared/numberFormat.js';
import { INDICATOR_PALETTE } from '../../shared/indicatorPalette.js';

const COLOR = INDICATOR_PALETTE.orange;
const countOf = (bar) =>
	Number.isSafeInteger(bar?.tradeCount) && bar.tradeCount >= 0 ? bar.tradeCount : null;

/** Combined spot/perpetual trades within each displayed candle. */
export class TapeSpeedRenderer extends SignedFlowIndicator {
	constructor(options = {}) {
		super({ ...options, field: 'tradeCount', showMidline: false });
		this.name = 'Aggregate Tape Speed';
	}

	formatDisplayValue(value) {
		return formatGroupedInteger(value);
	}

	updateRange() {
		const counts = (this.timeScale?.getVisibleData()?.data ?? [])
			.map(countOf)
			.filter(Number.isFinite);
		this.currentMin = 0;
		this.currentMax = Math.max(1, ...counts);
	}

	getCursorReadout(localY, height) {
		this.updateRange();
		return super.getCursorReadout(localY, height);
	}

	renderGuides() {}

	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		ctx.strokeStyle = COLOR;
		// One physical pixel, including on high-DPI displays.
		ctx.lineWidth = 1 / (ctx.getTransform?.().a || 1);
		ctx.setLineDash([]);
		ctx.beginPath();
		let connected = false;
		for (let index = 0; index < visible.data.length; index++) {
			const count = countOf(visible.data[index]);
			const pointX = this.timeScale.indexToX((visible.fromIndex ?? 0) + index);
			if (count === null || !Number.isFinite(pointX)) {
				connected = false;
				continue;
			}
			const pointY = this.valueToPaneY(count, y, height);
			if (connected) ctx.lineTo(pointX, pointY);
			else {
				// Keep a single available candle visible before a second point arrives.
				ctx.moveTo(pointX - ctx.lineWidth / 2, pointY);
				ctx.lineTo(pointX + ctx.lineWidth / 2, pointY);
			}
			connected = true;
		}
		ctx.stroke();
		ctx.restore();
	}

	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: countOf(bars.at(-1)), color: COLOR }
		]);
	}
}
