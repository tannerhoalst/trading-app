import { readFileSync } from "node:fs";
import { decimal, qty, price, integer } from "./fixed.js";
import { freeze, hash } from "./canonical.js";
export function loadConfig(
	path = new URL("./config/btc-paper.json", import.meta.url),
) {
	return validateConfig(JSON.parse(readFileSync(path, "utf8")));
}
export function validateConfig(input) {
	const c = structuredClone(input);
	const fields =
		"schema_version mode symbol venue product account initial_cash quantity_step price_tick minimum_notional target_quantity decision_latency_ms transport_latency_ms ack_latency_ms cancel_latency_ms order_ttl_ms taker_fee_bps participation_bps impact_bps risk assumptions".split(
			" ",
		);
	const riskFields =
		"version max_order_notional max_position_notional max_daily_loss max_drawdown max_orders_per_minute max_open_orders max_spread_bps max_slippage_bps max_market_age_ms max_publication_age_ms max_leverage_bps reconnect_cooldown_ms".split(
			" ",
		);
	if (
		Object.keys(c).some((key) => !fields.includes(key)) ||
		Object.keys(c.risk ?? {}).some((key) => !riskFields.includes(key))
	)
		throw new Error("Unknown configuration field");
	if (
		c.schema_version !== 1 ||
		!["observe", "shadow", "paper"].includes(c.mode)
	)
		throw new Error("Live execution is unavailable");
	if (
		c.symbol !== "BTCUSDT" ||
		c.venue !== "binance" ||
		c.product !== "linear_perpetual" ||
		c.account !== "local-simulation"
	)
		throw new Error("Unsupported instrument or account");
	for (const key of ["initial_cash", "minimum_notional"])
		if (decimal(c[key]) <= 0n) throw new Error(key);
	for (const key of ["quantity_step", "target_quantity"])
		if (qty(c[key]) <= 0n) throw new Error(key);
	if (
		price(c.price_tick) <= 0n ||
		qty(c.target_quantity) % qty(c.quantity_step)
	)
		throw new Error("Invalid symbol filters");
	for (const key of [
		"decision_latency_ms",
		"transport_latency_ms",
		"ack_latency_ms",
		"cancel_latency_ms",
	])
		integer(c[key], key, 1, 60000);
	integer(
		c.order_ttl_ms,
		"order TTL",
		c.transport_latency_ms + c.ack_latency_ms + 1,
		60000,
	);
	for (const key of ["taker_fee_bps", "impact_bps"])
		integer(c[key], key, 0, 1000);
	integer(c.participation_bps, "participation", 1, 10000);
	if (!c.risk || !c.risk.version || !c.assumptions)
		throw new Error("Missing versioned risk assumptions");
	for (const key of [
		"max_order_notional",
		"max_position_notional",
		"max_daily_loss",
		"max_drawdown",
	])
		if (decimal(c.risk[key]) <= 0n) throw new Error(key);
	for (const key of [
		"max_orders_per_minute",
		"max_open_orders",
		"max_market_age_ms",
		"max_publication_age_ms",
		"reconnect_cooldown_ms",
	])
		integer(c.risk[key], key, 1, 120000);
	for (const key of ["max_spread_bps", "max_slippage_bps"])
		integer(c.risk[key], key, 0, 1000);
	integer(c.risk.max_leverage_bps, "leverage", 1, 10000); // V1 is fully collateralized only.
	if (
		decimal(c.risk.max_order_notional) > decimal(c.risk.max_position_notional)
	)
		throw new Error("Order exceeds position cap");
	return freeze(c);
}
export const configHash = hash;
