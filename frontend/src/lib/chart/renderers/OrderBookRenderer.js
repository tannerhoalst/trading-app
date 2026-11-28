import { SignedFlowIndicator } from './SignedFlowIndicator.js';
import { renderValueAxis } from './ValueAxis.js';

/** Render immutable server rollups on the existing time axis. Missing intervals break the trace. */
export class OrderBookRenderer extends SignedFlowIndicator {
	constructor(kind, options = {}) {
		super({
			...options,
			field: 'bookValue',
			fixedRange: kind === 'obi' ? 100 : null,
			decimalValues: true
		});
		this.kind = kind;
		this.rows = new Map();
		this.band = 0;
		this.normalized = true;
		this.status = 'awaiting book data';
	}
	getLabel() {
		const unit =
			this.kind === 'obi'
				? ['best', '1 bp', '5 bp', '10 bp'][this.band]
				: this.normalized
					? 'depth normalized'
					: 'BTC';
		return `${this.kind.toUpperCase()} · Binance perp · ${unit}`;
	}
	value(row) {
		if (!row) return null;
		return this.kind === 'obi'
			? row.obi[this.band]
			: this.normalized
				? row.normalized_ofi
				: row.ofi;
	}
	tooltip(time) {
		const row = this.rows.get(time);
		const band = this.kind === 'obi' ? this.band : 0;
		return `${this.getLabel()} · ${this.kind === 'obi' ? 'time-weighted mean' : 'sum of atomic events'} · coverage ${row ? (100 * row.coverage[band]).toFixed(1) : '0'}% · ${row?.provisional ? 'provisional' : row?.complete ? 'complete' : 'unavailable'} · ${this.status}`;
	}

	render(ctx, x, y, width, height) {
		const scale = this.timeScale;
		if (!scale) return;
		const visible = scale.getVisibleData();
		// Adapt display rows; no financial feature is calculated here.
		const adapted = {
			...visible,
			data: (visible?.data ?? []).map((bar) => ({
				...bar,
				bookValue: this.value(this.rows.get(bar.time))
			}))
		};
		this.timeScale = Object.create(scale);
		this.timeScale.getVisibleData = () => adapted;
		try {
			super.render(ctx, x, y, width, height);
		} finally {
			this.timeScale = scale;
		}
		ctx.fillStyle = '#94a3b8';
		ctx.font = '10px sans-serif';
		ctx.textAlign = 'left';
		ctx.fillText(this.status, x + 8, y + height - 5, Math.max(0, width - this.yAxisWidth - 16));
	}
	renderValues(ctx, x, y, width, height, visible) {
		ctx.save();
		ctx.beginPath();
		ctx.rect(x, y, width, height);
		ctx.clip();
		ctx.strokeStyle = '#22d3ee';
		ctx.lineWidth = 1.3;
		ctx.setLineDash([]);
		ctx.beginPath();
		let connected = false;
		const zero = this.valueToPaneY(0, y, height);
		const barWidth = Math.max(1, Math.min(12, this.timeScale.getBarWidth() * 0.8));
		for (let i = 0; i < visible.data.length; i++) {
			const value = visible.data[i].bookValue;
			if (value === null || !Number.isFinite(value)) {
				connected = false;
				continue;
			}
			const px = this.timeScale.indexToX((visible.fromIndex ?? 0) + i);
			const py = this.valueToPaneY(value, y, height);
			if (this.kind === 'ofi') {
				ctx.fillStyle = value >= 0 ? '#22d3ee' : '#ef4444';
				ctx.fillRect(
					px - barWidth / 2,
					Math.min(py, zero),
					barWidth,
					Math.max(1, Math.abs(py - zero))
				);
			} else {
				if (connected) ctx.lineTo(px, py);
				else {
					ctx.moveTo(px - 0.5, py);
					ctx.lineTo(px, py);
				}
				connected = true;
			}
		}
		ctx.stroke();
		ctx.restore();
	}
	renderYAxis(ctx, x, y, width, height, bars) {
		renderValueAxis(this, ctx, x, y, width, height, [
			{ value: bars.at(-1)?.bookValue ?? null, color: this.valueBoxColor }
		]);
	}
}
