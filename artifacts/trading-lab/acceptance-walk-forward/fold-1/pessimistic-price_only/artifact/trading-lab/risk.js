import { abs, notional, decimal, price, qty, BPS, fee } from "./fixed.js";
import { hash } from "./canonical.js";
export const active = (order) =>
	!["filled", "cancelled", "expired", "rejected"].includes(order.state);
export class Risk {
	constructor(config) {
		this.config = config;
		this.version = hash(config.risk);
		this.halted = null;
		this.day = null;
		this.dayStart = null;
		this.peak = null;
		this.cooldownUntil = 0;
		this.submissions = [];
	}
	observe(now, ledger) {
		const equity = ledger.equity();
		const day = Math.floor(now / 86400000);
		if (day !== this.day) {
			this.day = day;
			this.dayStart = equity;
		}
		this.peak = this.peak === null || equity > this.peak ? equity : this.peak;
		if (this.dayStart - equity >= decimal(this.config.risk.max_daily_loss))
			this.halted ??= "daily_loss";
		if (this.peak - equity >= decimal(this.config.risk.max_drawdown))
			this.halted ??= "drawdown";
		if (equity <= 0n) this.halted ??= "insolvent";
		const exposure = notional(ledger.mark, ledger.position);
		if (exposure > decimal(this.config.risk.max_position_notional))
			this.halted ??= "marked_position_limit";
		if (exposure * BPS > equity * BigInt(this.config.risk.max_leverage_bps))
			this.halted ??= "collateral_breach";
		return this.halted;
	}
	check(intent, { now, market, ledger, orders, eligible }) {
		const c = this.config,
			limits = c.risk,
			reasons = [];
		let estimates = null;
		this.observe(now, ledger);
		const open = [...orders.values()].filter(active);
		const q = qty(intent.quantity),
			direction =
				intent.side === "buy" ? 1n : intent.side === "sell" ? -1n : 0n;
		const reducing =
			intent.reduce_only === true &&
			direction * ledger.position < 0n &&
			q <= abs(ledger.position);
		if (
			intent.symbol !== c.symbol ||
			intent.venue !== c.venue ||
			intent.account !== c.account ||
			intent.type !== "market_ioc" ||
			!direction
		)
			reasons.push("instrument_or_order_not_allowed");
		if (q <= 0n || q % qty(c.quantity_step)) reasons.push("quantity_filter");
		if (intent.reduce_only && !reducing) reasons.push("invalid_reduce_only");
		if (this.halted && !reducing) reasons.push("halted:" + this.halted);
		if (now < this.cooldownUntil && !reducing)
			reasons.push("reconnect_cooldown");
		if (!eligible && !reducing) reasons.push("ineligible_features");
		if (open.some((o) => o.state === "unknown"))
			reasons.push("reconciliation_required");
		if (open.length >= limits.max_open_orders) reasons.push("open_order_limit");
		this.submissions = this.submissions.filter((t) => now - t < 60000);
		if (this.submissions.length >= limits.max_orders_per_minute)
			reasons.push("order_rate_limit");
		if (
			!market ||
			now < market.available_at_ms ||
			now - market.available_at_ms > limits.max_market_age_ms ||
			now < market.exchange_at_ms ||
			now - market.exchange_at_ms > limits.max_market_age_ms
		)
			reasons.push("stale_execution_market");
		if (market) {
			const bid = price(market.bids[0][0]),
				ask = price(market.asks[0][0]),
				mid = (bid + ask) / 2n;
			if ((ask - bid) * BPS > mid * BigInt(limits.max_spread_bps))
				reasons.push("spread_limit");
			const p = direction > 0n ? ask : bid,
				value = notional(p, q);
			// Reserve the adverse-price bound for every outstanding order, irrespective of direction.
			const upper = p + fee(p, BigInt(limits.max_slippage_bps));
			const worstValue = notional(upper, q);
			const reserved = open.reduce(
				(sum, o) => sum + notional(o.reserve_price, o.remaining),
				0n,
			);
			const exposure = notional(mid, ledger.position);
			if (value < decimal(c.minimum_notional)) reasons.push("minimum_notional");
			if (worstValue > decimal(limits.max_order_notional))
				reasons.push("order_notional_limit");
			const worst = reducing
				? exposure + reserved
				: exposure + reserved + worstValue;
			if (!reducing && worst > decimal(limits.max_position_notional))
				reasons.push("position_limit");
			const equity = ledger.equity(mid),
				commission = fee(worstValue, BigInt(c.taker_fee_bps));
			estimates = {
				notional_quote_micros: value.toString(),
				fee_budget_quote_micros: commission.toString(),
				reserved_quote_micros: reserved.toString(),
				worst_exposure_quote_micros: worst.toString(),
				equity_quote_micros: equity.toString(),
			};
			if (
				!reducing &&
				(worst + commission) * BPS > equity * BigInt(limits.max_leverage_bps)
			)
				reasons.push("collateral_limit");
			if (BigInt(c.impact_bps) > BigInt(limits.max_slippage_bps))
				reasons.push("impact_limit");
		}
		return {
			approved: reasons.length === 0,
			reasons,
			estimates,
			risk_version: this.version,
		};
	}
}
