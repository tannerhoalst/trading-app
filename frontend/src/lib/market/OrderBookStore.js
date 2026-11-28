/** Server-computed book features only; no reconstruction or financial calculations in the browser. */
export class OrderBookStore {
	constructor() {
		this.rows = new Map();
		this.epoch = null;
		this.revision = 0;
		this.status = 'awaiting book data';
	}
	apply(message, timeframe, subscriptionId, symbol) {
		if (message.subscription_id !== subscriptionId || message.timeframe !== timeframe) return false;
		if (
			message.schema !== 1 ||
			message.symbol !== symbol ||
			message.venue !== 'binance' ||
			message.market !== 'perpetual' ||
			!Array.isArray(message.bars) ||
			message.bars.length > 20161 ||
			!Number.isSafeInteger(message.revision) ||
			typeof message.epoch !== 'string' ||
			typeof message.replace !== 'boolean' ||
			!Number.isSafeInteger(message.retained_from_ms)
		) {
			throw new Error('Invalid order-book feature contract');
		}
		if (message.epoch === this.epoch && message.revision < this.revision) return false;
		if (!message.replace && message.epoch !== this.epoch)
			throw new Error('Book epoch requires a snapshot');
		const finite = (v) => v === null || Number.isFinite(v);
		let previous = -1;
		for (const row of message.bars) {
			if (
				!Number.isSafeInteger(row.time) ||
				row.time <= previous ||
				!Array.isArray(row.obi) ||
				row.obi.length !== 4 ||
				row.obi.some((v) => !finite(v) || (v !== null && Math.abs(v) > 100.000001)) ||
				!finite(row.ofi) ||
				!finite(row.normalized_ofi) ||
				!Array.isArray(row.coverage) ||
				row.coverage.length !== 4 ||
				row.coverage.some((v) => !Number.isFinite(v) || v < 0 || v > 1.000001) ||
				typeof row.provisional !== 'boolean' ||
				typeof row.complete !== 'boolean'
			) {
				throw new Error('Invalid order-book bar');
			}
			previous = row.time;
		}
		const rows = message.replace ? new Map() : this.rows;
		for (const [time] of rows) if (time < message.retained_from_ms) rows.delete(time);
		for (const row of message.bars) rows.set(row.time, row);
		this.rows = rows;
		this.epoch = message.epoch;
		this.revision = message.revision;
		this.status = message.eligible ? 'live · current candle provisional' : message.status;
		return true;
	}
}
