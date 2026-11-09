// Decimal strings at I/O; integer BTC satoshis and USD millionths internally.
export const BASE = 100000000n;
export const QUOTE = 1000000n;
export const BPS = 10000n;
export const abs = (n) => (n < 0n ? -n : n);
export const sign = (n) => (n < 0n ? -1n : n > 0n ? 1n : 0n);
export const min = (a, b) => (a < b ? a : b);
export function decimal(value, digits = 6) {
	if (
		typeof value !== "string" ||
		!/^-?(0|[1-9]\d*)(\.\d+)?$/.test(value) ||
		value.length > 40
	)
		throw new Error("Expected bounded decimal string");
	const negative = value.startsWith("-");
	const [whole, fraction = ""] = value.replace("-", "").split(".");
	if (fraction.length > digits)
		throw new Error("Decimal precision exceeds contract");
	return (negative ? -1n : 1n) * BigInt(whole + fraction.padEnd(digits, "0"));
}
export function format(value, digits = 6) {
	const text = abs(value)
		.toString()
		.padStart(digits + 1, "0");
	return `${value < 0n ? "-" : ""}${text.slice(0, -digits)}.${text.slice(-digits)}`;
}
export const qty = (value) => decimal(value, 8);
export const price = (value) => decimal(value, 6);
export const notional = (p, q) => (p * abs(q)) / BASE;
export const ceilDiv = (n, d) => {
	if (n < 0n || d <= 0n) throw new Error("Invalid positive division");
	return (n + d - 1n) / d;
};
export const fee = (value, bps) => ceilDiv(value * bps, BPS);
export function integer(value, name, min = 0, max = Number.MAX_SAFE_INTEGER) {
	if (!Number.isSafeInteger(value) || value < min || value > max)
		throw new Error(`Invalid ${name}`);
	return value;
}
