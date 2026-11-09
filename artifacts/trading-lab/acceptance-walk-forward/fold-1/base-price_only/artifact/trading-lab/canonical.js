import { createHash } from "node:crypto";
export function canonical(value) {
	if (value === null || typeof value === "boolean" || typeof value === "string")
		return JSON.stringify(value);
	if (typeof value === "bigint") return JSON.stringify(value.toString());
	if (typeof value === "number" && Number.isFinite(value))
		return JSON.stringify(value);
	if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
	if (value && Object.getPrototypeOf(value) === Object.prototype)
		return `{${Object.keys(value)
			.sort()
			.map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`)
			.join(",")}}`;
	throw new Error("Noncanonical value");
}
export const hash = (value) =>
	createHash("sha256")
		.update(typeof value === "string" ? value : canonical(value))
		.digest("hex");
export function freeze(value) {
	if (value && typeof value === "object") {
		Object.values(value).forEach(freeze);
		Object.freeze(value);
	}
	return value;
}
