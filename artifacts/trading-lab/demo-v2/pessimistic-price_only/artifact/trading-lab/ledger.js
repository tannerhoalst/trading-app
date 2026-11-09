import {
	abs,
	sign,
	min,
	price,
	qty,
	decimal,
	notional,
	format,
	ceilDiv,
} from "./fixed.js";
import { canonical } from "./canonical.js";
export class Ledger {
	constructor(initialCash) {
		this.initial = decimal(initialCash);
		this.cash = this.initial;
		this.position = 0n;
		this.cost = 0n;
		this.realized = 0n;
		this.fees = 0n;
		this.funding = 0n;
		this.mark = 0n;
		this.fills = new Map();
		this.settlements = new Map();
	}
	applyFill(fill) {
		const bytes = canonical(fill);
		if (this.fills.has(fill.id)) {
			if (this.fills.get(fill.id) !== bytes)
				throw new Error("Conflicting fill identity");
			return false;
		}
		const p = price(fill.price),
			q = qty(fill.quantity),
			direction = fill.side === "buy" ? 1n : fill.side === "sell" ? -1n : 0n;
		const commission = decimal(fill.fee);
		if (!fill.id || p <= 0n || q <= 0n || !direction || commission < 0n)
			throw new Error("Invalid fill");
		const signed = direction * q;
		let realized = 0n;
		if (!this.position || sign(this.position) === direction)
			this.cost += notional(p, q);
		else {
			const closed = min(abs(this.position), q);
			const basis = (this.cost * closed) / abs(this.position);
			realized = sign(this.position) * (notional(p, closed) - basis);
			this.cost -= basis;
			if (q > closed) this.cost = notional(p, q - closed);
		}
		this.position += signed;
		this.realized += realized;
		this.fees += commission;
		this.cash += realized - commission;
		if (this.position === 0n && this.cost !== 0n)
			throw new Error("Ledger cost invariant");
		this.fills.set(fill.id, bytes);
		return true;
	}
	settle(event) {
		const bytes = canonical(event);
		if (this.settlements.has(event.id)) {
			if (this.settlements.get(event.id) !== bytes)
				throw new Error("Conflicting funding identity");
			return false;
		}
		const rate = decimal(event.rate, 8),
			p = price(event.mark_price);
		if (!event.id || abs(rate) > 10000000n || p <= 0n)
			throw new Error("Invalid funding settlement");
		// Positive funding: longs pay. Debits round up, credits down to one quote micro-unit.
		const numerator = -sign(this.position) * rate * notional(p, this.position);
		const payment =
			numerator < 0n
				? -ceilDiv(-numerator, 100000000n)
				: numerator / 100000000n;
		this.cash += payment;
		this.funding += payment;
		this.settlements.set(event.id, bytes);
		return true;
	}
	equity(mark = this.mark) {
		return (
			this.cash +
			(this.position
				? sign(this.position) * (notional(mark, this.position) - this.cost)
				: 0n)
		);
	}
	snapshot() {
		return {
			cash: format(this.cash),
			position: format(this.position, 8),
			cost_basis: format(this.cost),
			realized_pnl: format(this.realized),
			unrealized_pnl: format(this.equity() - this.cash),
			equity: format(this.equity()),
			fees: format(this.fees),
			funding: format(this.funding),
			mark_price: format(this.mark),
		};
	}
}
